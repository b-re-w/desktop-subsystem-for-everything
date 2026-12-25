//! Ends a test whose programs never end, and says where each of them stands.

use std::ffi::c_void;
use std::fmt::Write;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use dsx_base::user::OwnedHandle;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadContext, ReadProcessMemory, SetErrorMode, Wow64GetThreadContext, CONTEXT,
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, WOW64_CONTEXT,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
    Thread32First, Thread32Next, MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE,
    TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE;
use windows_sys::Win32::System::Threading::{
    IsWow64Process2, OpenProcess, OpenThread, ResumeThread, SuspendThread, TerminateProcess,
    PROCESS_QUERY_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_READ, THREAD_GET_CONTEXT,
    THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};

/// All tests together take seconds.
const LIMIT: Duration = Duration::from_secs(120);

/// Watches a test until it is dropped.
pub struct Watch {
    done: Option<Sender<()>>,
    watching: Option<JoinHandle<()>>,
    was_stuck: Arc<AtomicBool>,
}

impl Watch {
    pub fn new() -> Watch {
        // A program that cannot be loaded ends with the reason, in place of a message box that waits
        // for somebody to close it. Those this one starts take it over.
        // SAFETY: the call takes marks.
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
        let test = std::thread::current().name().unwrap_or("?").to_owned();
        let (done, is_done) = channel();
        let was_stuck = Arc::new(AtomicBool::new(false));
        let stuck = was_stuck.clone();
        let watching = std::thread::spawn(move || {
            while is_done.recv_timeout(LIMIT) == Err(RecvTimeoutError::Timeout) {
                stuck.store(true, Ordering::Relaxed);
                let started = started_from_here();
                eprintln!("{test} waits since {LIMIT:?}; {}", say(&started));
                for (id, ..) in &started {
                    end(*id);
                }
            }
        });
        Watch {
            done: Some(done),
            watching: Some(watching),
            was_stuck,
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.done.take();
        if let Some(watching) = self.watching.take() {
            let _ = watching.join();
        }
        if self.was_stuck.load(Ordering::Relaxed) && !std::thread::panicking() {
            panic!("a program of this test did not end");
        }
    }
}

fn text(letters: &[u16]) -> String {
    let end = letters.iter().position(|letter| *letter == 0);
    String::from_utf16_lossy(&letters[..end.unwrap_or(letters.len())])
}

fn snapshot(what: u32, process: u32) -> Option<OwnedHandle> {
    // SAFETY: the call takes numbers.
    let taken = unsafe { CreateToolhelp32Snapshot(what, process) };
    (taken != INVALID_HANDLE_VALUE).then_some(OwnedHandle(taken))
}

/// The processes this one started, and those they did: the number, who started it, and its name.
fn started_from_here() -> Vec<(u32, u32, String)> {
    let mut all = Vec::new();
    if let Some(list) = snapshot(TH32CS_SNAPPROCESS, 0) {
        let mut one = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure says its own size.
        let mut more = unsafe { Process32FirstW(list.0, &mut one) };
        while more != 0 {
            let name = text(&one.szExeFile);
            all.push((one.th32ProcessID, one.th32ParentProcessID, name));
            // SAFETY: as above.
            more = unsafe { Process32NextW(list.0, &mut one) };
        }
    }
    let mut found: Vec<(u32, u32, String)> = Vec::new();
    let own = std::process::id();
    loop {
        let next = all.iter().position(|(id, from, _)| {
            *id != own && (*from == own || found.iter().any(|(known, ..)| known == from))
        });
        match next {
            Some(at) => found.push(all.swap_remove(at)),
            None => return found,
        }
    }
}

fn end(id: u32) {
    // SAFETY: the call checks the number, and the handle is this function's own.
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, id);
        if !process.is_null() {
            TerminateProcess(OwnedHandle(process).0, 1);
        }
    }
}

fn say(started: &[(u32, u32, String)]) -> String {
    let mut said = String::from("what it started and is still there:\n");
    for (id, from, name) in started {
        let _ = writeln!(said, "  {name} ({id}), started by {from}");
        let modules = modules(*id);
        for thread in threads(*id) {
            let _ = writeln!(
                said,
                "    thread {thread}: {}",
                stands(*id, thread, &modules)
            );
        }
        let names: Vec<&str> = modules.iter().map(|module| &*module.name).collect();
        let _ = writeln!(said, "    has {}", names.join(" "));
    }
    let _ = writeln!(said, "their windows: {:?}", windows(started));
    said
}

struct Module {
    name: String,
    at: Range<u64>,
}

fn modules(process: u32) -> Vec<Module> {
    let mut found = Vec::new();
    let Some(list) = snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, process) else {
        return found;
    };
    let mut one = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure says its own size.
    let mut more = unsafe { Module32FirstW(list.0, &mut one) };
    while more != 0 {
        let first = one.modBaseAddr as u64;
        found.push(Module {
            name: text(&one.szModule),
            at: first..first + u64::from(one.modBaseSize),
        });
        // SAFETY: as above.
        more = unsafe { Module32NextW(list.0, &mut one) };
    }
    found
}

fn threads(process: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let Some(list) = snapshot(TH32CS_SNAPTHREAD, 0) else {
        return found;
    };
    let mut one = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure says its own size.
    let mut more = unsafe { Thread32First(list.0, &mut one) };
    while more != 0 {
        if one.th32OwnerProcessID == process {
            found.push(one.th32ThreadID);
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(list.0, &mut one) };
    }
    found
}

/// Memory of another process, which may not be there.
struct Memory(OwnedHandle);

impl Memory {
    fn read(&self, at: u64, length: usize) -> Vec<u8> {
        let mut room = vec![0u8; length];
        let mut done = 0;
        // SAFETY: the room is as long as said; the call checks the other side.
        unsafe {
            ReadProcessMemory(
                self.0 .0,
                at as *const c_void,
                room.as_mut_ptr().cast(),
                length,
                &mut done,
            )
        };
        room.truncate(done);
        room
    }

    fn number(&self, at: u64) -> u32 {
        let read = self.read(at, 4);
        read.try_into().map_or(0, u32::from_le_bytes)
    }

    /// The module `address` is in, and the exported function that begins last before it.
    fn name(&self, address: u64, modules: &[Module]) -> Option<String> {
        let module = modules.iter().find(|module| module.at.contains(&address))?;
        let base = module.at.start;
        let offset = (address - base) as u32;
        let header = base + u64::from(self.number(base + 0x3c));
        // The list of exports is the first of the lists, whose place the size of a word changes.
        let is_wide = self.number(header + 24) & 0xffff == 0x20b;
        let exports = self.number(header + if is_wide { 136 } else { 120 });
        let mut nearest: Option<(u32, u32)> = None;
        if exports != 0 {
            let exports = base + u64::from(exports);
            let list = |at: u64, count: u32, size: usize| {
                self.read(
                    base + u64::from(self.number(exports + at)),
                    count as usize * size,
                )
            };
            let functions = list(28, self.number(exports + 20), 4);
            let count = self.number(exports + 24);
            let (names, numbers) = (list(32, count, 4), list(36, count, 2));
            for (name, number) in names.chunks_exact(4).zip(numbers.chunks_exact(2)) {
                let at = usize::from(u16::from_le_bytes([number[0], number[1]])) * 4;
                let Some(function) = functions.get(at..at + 4) else {
                    continue;
                };
                let function = u32::from_le_bytes(function.try_into().ok()?);
                if function <= offset && nearest.is_none_or(|(known, _)| function > known) {
                    nearest = Some((function, u32::from_le_bytes(name.try_into().ok()?)));
                }
            }
        }
        Some(match nearest {
            Some((function, name)) => {
                let letters = self.read(base + u64::from(name), 64);
                let name: Vec<u8> = letters.into_iter().take_while(|byte| *byte != 0).collect();
                let name = String::from_utf8_lossy(&name).into_owned();
                format!("{}!{name}+{:#x}", module.name, offset - function)
            }
            None => format!("{}+{offset:#x}", module.name),
        })
    }
}

/// Room for what the processor holds, placed as the host asks for it.
#[repr(C, align(16))]
struct Aligned<T>(T);

/// Where a thread is: its next instruction, and the addresses in programs that are on its stack,
/// among which are the calls it is in.
fn stands(process: u32, thread: u32, modules: &[Module]) -> String {
    // SAFETY: the calls check the numbers, every handle is this function's own, and each structure
    // says which of its parts it asks for.
    let (memory, now, stack, word) = unsafe {
        let opened = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, process);
        let rights = THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION | THREAD_SUSPEND_RESUME;
        let asked = OpenThread(rights, 0, thread);
        if opened.is_null() || asked.is_null() {
            return format!("closed: {}", std::io::Error::last_os_error());
        }
        let (opened, asked) = (OwnedHandle(opened), OwnedHandle(asked));
        let (mut guest, mut host): (IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE) = (0, 0);
        IsWow64Process2(opened.0, &mut guest, &mut host);
        // One that never began was suspended before.
        let times = SuspendThread(asked.0);
        let read = if guest != 0 {
            let mut context: WOW64_CONTEXT = std::mem::zeroed();
            context.ContextFlags = 0x0001_0003;
            let done = Wow64GetThreadContext(asked.0, &mut context);
            (done != 0).then_some((u64::from(context.Eip), u64::from(context.Esp), 4))
        } else {
            let mut context: Aligned<CONTEXT> = std::mem::zeroed();
            #[cfg(target_arch = "x86_64")]
            const PARTS: u32 = 0x0010_0003;
            #[cfg(target_arch = "aarch64")]
            const PARTS: u32 = 0x0040_0003;
            context.0.ContextFlags = PARTS;
            let done = GetThreadContext(asked.0, &mut context.0);
            #[cfg(target_arch = "x86_64")]
            let place = (context.0.Rip, context.0.Rsp, 8);
            #[cfg(target_arch = "aarch64")]
            let place = (context.0.Pc, context.0.Sp, 8);
            (done != 0).then_some(place)
        };
        let why = std::io::Error::last_os_error();
        ResumeThread(asked.0);
        let Some((now, stack, word)) = read else {
            return format!("no place to read: {why}");
        };
        if times > 0 {
            return format!("suspended {times} times at {now:#x}");
        }
        (Memory(opened), now, stack, word)
    };
    let first = memory.name(now, modules);
    let stack = memory.read(stack, 8192);
    let calls = stack.chunks_exact(word).filter_map(|bytes| {
        let mut address = [0; 8];
        address[..word].copy_from_slice(bytes);
        memory.name(u64::from_le_bytes(address), modules)
    });
    let calls: Vec<String> = calls.take(24).collect();
    let first = first.unwrap_or_else(|| format!("{now:#x}"));
    format!("at {first}, on its stack {}", calls.join(" "))
}

/// The texts of the windows of `started`, such as a message that waits to be closed.
fn windows(started: &[(u32, u32, String)]) -> Vec<String> {
    struct Asked<'a>(&'a [(u32, u32, String)], Vec<String>);
    unsafe extern "system" fn each(window: HWND, asked: LPARAM) -> BOOL {
        let mut room = [0u16; 512];
        // SAFETY: the room is as long as said, and `asked` is that of the call below, which the host
        // calls this for on the same thread.
        unsafe {
            let known = &mut *(asked as *mut Asked);
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            if known.0.iter().any(|(id, ..)| *id == process) && IsWindowVisible(window) != 0 {
                let length = GetWindowTextW(window, room.as_mut_ptr(), room.len() as i32);
                if length > 0 {
                    known
                        .1
                        .push(String::from_utf16_lossy(&room[..length as usize]));
                }
                EnumChildWindows(window, Some(each), asked);
            }
        }
        1
    }
    let mut asked = Asked(started, Vec::new());
    // SAFETY: what is asked outlives the call.
    unsafe { EnumWindows(Some(each), &raw mut asked as LPARAM) };
    asked.1
}
