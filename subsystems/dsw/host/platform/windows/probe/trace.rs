//! Opens a package as the sandbox's installer does, and says what the host refused on the way: each
//! call of the kernel that failed, with the name and the access it was for. The same on the host
//! itself shows which of them matter.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Mutex;

use dsw_detours::{DetourAttach, DetourTransactionBegin, DetourTransactionCommit};
use windows::core::HSTRING;
use windows_sys::core::{w, GUID, HRESULT, PCSTR, PCWSTR};
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetTempFileNameW, GetTempPathW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL,
    FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    MsiCloseHandle, MsiEnableLogW, MsiOpenDatabaseW, MsiOpenPackageExW, MsiSetInternalUI,
    INSTALLUILEVEL_NONE,
};
use windows_sys::Win32::System::Com::StructuredStorage::{
    StgCreateStorageEx, StgOpenStorageEx, STGFMT_DOCFILE, STGFMT_STORAGE,
};
use windows_sys::Win32::System::Com::{
    STGM_CREATE, STGM_DELETEONRELEASE, STGM_READ, STGM_READWRITE, STGM_SHARE_DENY_NONE,
    STGM_SHARE_DENY_WRITE, STGM_SHARE_EXCLUSIVE, STGM_TRANSACTED,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

/// `STATUS_OBJECT_NAME_NOT_FOUND` and the like are told as well: a file that is missing in the
/// container alone is one that is refused.
static HEARD: Mutex<Vec<(bool, String)>> = Mutex::new(Vec::new());
static LISTENS: AtomicBool = AtomicBool::new(false);

fn hear(name: &str, status: i32, said: impl FnOnce() -> String) {
    if LISTENS.load(Ordering::Relaxed) {
        // SAFETY: the call takes nothing.
        let thread = unsafe { GetCurrentThreadId() };
        let line = format!("{status:#010x} {name} {} [{thread}]", said());
        if let Ok(mut heard) = HEARD.lock() {
            heard.push((status < 0, line));
        }
    }
}

#[repr(C)]
struct Text {
    length: u16,
    room: u16,
    letters: *const u16,
}

#[repr(C)]
struct Object {
    length: u32,
    root: *mut c_void,
    name: *const Text,
}

/// The text at `text`, one of the kernel's.
fn text(text: usize) -> String {
    // SAFETY: a pointer that was given to the kernel, which is null or good.
    unsafe {
        match (text as *const Text).as_ref() {
            Some(text) if !text.letters.is_null() => {
                let length = usize::from(text.length / 2);
                String::from_utf16_lossy(std::slice::from_raw_parts(text.letters, length))
            }
            _ => String::new(),
        }
    }
}

/// The access that was asked for, and the name of what.
fn object(access: usize, object: usize) -> String {
    // SAFETY: as above.
    let named = unsafe { (object as *const Object).as_ref() };
    let (root, name) = named.map_or((null_mut(), String::new()), |object| {
        (object.root, text(object.name as usize))
    });
    let below = if root.is_null() {
        String::new()
    } else {
        format!(" below {root:?}")
    };
    format!("access {:#x} {name:?}{below}", access as u32)
}

/// Declares what is heard: a function with as many arguments as named, and what is said of them.
macro_rules! heard {
    ($($name:ident($($arg:ident)*) $said:expr;)*) => {
        $(
            #[allow(non_snake_case)]
            mod $name {
                use super::*;
                pub static PLACE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
                type Function = unsafe extern "system" fn($(heard!(@ $arg)),*) -> i32;
                pub const OURS: Function = ours;

                #[allow(clippy::too_many_arguments)]
                unsafe extern "system" fn ours($($arg: usize),*) -> i32 {
                    // SAFETY: the place holds a function of this type, given its caller's own
                    // arguments. What is said reads them, before the function changes any.
                    unsafe {
                        let real: Function = std::mem::transmute(PLACE.load(Ordering::Relaxed));
                        let listens = LISTENS.load(Ordering::Relaxed);
                        let said = if listens { $said } else { String::new() };
                        let status = real($($arg),*);
                        hear(stringify!($name), status, || said);
                        status
                    }
                }
            }
        )*
        const ALL: &[(&str, &AtomicPtr<c_void>, *const c_void)] = &[
            $((
                concat!(stringify!($name), "\0"),
                &$name::PLACE,
                $name::OURS as *const c_void,
            )),*
        ];
    };
    (@ $arg:ident) => { usize };
}

heard! {
    NtCreateFile(_a b c _d _e _f g h i _j _k)
        format!("{} shares {g:#x} how {h} options {i:#x}", object(b, c));
    NtOpenFile(_a b c _d e f) format!("{} shares {e:#x} options {f:#x}", object(b, c));
    NtQueryAttributesFile(a _b) object(0, a);
    NtQueryFullAttributesFile(a _b) object(0, a);
    NtDeleteFile(a) object(0, a);
    NtOpenKey(_a b c) object(b, c);
    NtOpenKeyEx(_a b c _d) object(b, c);
    NtCreateKey(_a b c _d _e _f _g) object(b, c);
    NtQueryValueKey(a b _c _d _e _f) format!("{:?} of {a:#x}", text(b));
    NtSetValueKey(a b _c _d _e _f) format!("{:?} of {a:#x}", text(b));
    NtOpenSection(_a b c) object(b, c);
    NtCreateSection(_a b c _d e f _g) format!("{} pages {e:#x} kind {f:#x}", object(b, c));
    NtCreateMutant(_a b c _d) object(b, c);
    NtOpenMutant(_a b c) object(b, c);
    NtCreateEvent(_a b c _d _e) object(b, c);
    NtOpenEvent(_a b c) object(b, c);
    NtCreateSemaphore(_a b c _d _e) object(b, c);
    NtOpenSemaphore(_a b c) object(b, c);
    NtOpenDirectoryObject(_a b c) object(b, c);
    NtOpenSymbolicLinkObject(_a b c) object(b, c);
    NtOpenProcess(_a b c _d) object(b, c);
    NtOpenThread(_a b c _d) object(b, c);
    NtOpenProcessToken(_a b _c) object(b, 0);
    NtOpenProcessTokenEx(_a b _c _d) object(b, 0);
    NtOpenThreadToken(_a b _c _d) object(b, 0);
    NtOpenThreadTokenEx(_a b _c _d _e) object(b, 0);
    NtDuplicateToken(_a b c _d e _f) format!("{} type {e}", object(b, c));
    NtDuplicateObject(_a b _c _d e _f g) format!("{b:#x} access {e:#x} options {g:#x}");
    NtAdjustPrivilegesToken(_a _b _c _d _e _f) String::new();
    NtQueryInformationToken(_a b _c d _e) format!("class {b} length {d}");
    NtSetInformationToken(_a b _c _d) format!("class {b}");
    NtSetInformationThread(_a b _c _d) format!("class {b}");
    NtSetInformationProcess(_a b _c _d) format!("class {b}");
    NtQueryInformationFile(a _b _c _d e) format!("class {e} of {a:#x}");
    NtSetInformationFile(a _b _c _d e) format!("class {e} of {a:#x}");
    NtQueryVolumeInformationFile(a _b _c _d e) format!("class {e} of {a:#x}");
    NtReadFile(a _b _c _d _e _f g _h _i) format!("{g} bytes of {a:#x}");
    NtWriteFile(a _b _c _d _e _f g _h _i) format!("{g} bytes of {a:#x}");
    NtLockFile(a _b _c _d _e _f _g _h _i _j) format!("{a:#x}");
    NtFsControlFile(a _b _c _d _e f _g _h _i _j) format!("code {f:#x} of {a:#x}");
    NtDeviceIoControlFile(a _b _c _d _e f _g _h _i _j) format!("code {f:#x} of {a:#x}");
    NtSetSecurityObject(a b _c) format!("parts {b:#x} of {a:#x}");
    NtQuerySecurityObject(a b _c _d _e) format!("parts {b:#x} of {a:#x}");
    NtAlpcConnectPort(_a b _c _d _e _f _g _h _i _j _k) format!("{:?}", text(b));
    NtAlpcConnectPortEx(_a b _c _d _e _f _g _h _i _j _k) object(0, b);
    LdrLoadDll(_a _b c _d) format!("{:?}", text(c));
    CoCreateInstance(a _b c _d _e) format!("{} context {c:#x}", class(a));
}

fn class(class: usize) -> String {
    // SAFETY: the caller's class, which is null or good.
    unsafe { (class as *const GUID).as_ref() }.map_or(String::new(), |class| {
        let [a, b, c, d, e, f, g, h] = class.data4;
        format!(
            "{:08x}-{:04x}-{:04x}-{a:02x}{b:02x}-{c:02x}{d:02x}{e:02x}{f:02x}{g:02x}{h:02x}",
            class.data1, class.data2, class.data3
        )
    })
}

/// Puts what hears in front of every function above.
fn start() {
    // SAFETY: each function has as many arguments as ours in front of it, and the places live as
    // long as the program. No other thread runs one now.
    unsafe {
        let begun = DetourTransactionBegin();
        for (name, place, ours) in ALL {
            let library = match name.starts_with("Co") {
                true => GetModuleHandleW(w!("combase.dll")),
                false => GetModuleHandleW(w!("ntdll.dll")),
            };
            let Some(real) = GetProcAddress(library, name.as_ptr() as PCSTR) else {
                eprintln!("  the host has no {name}");
                continue;
            };
            place.store(real as *mut c_void, Ordering::Relaxed);
            let taken = DetourAttach(place.as_ptr(), ours.cast_mut());
            if taken != 0 {
                eprintln!("  {name} is not heard: {taken}");
            }
        }
        eprintln!("  hearing: {begun}, {}", DetourTransactionCommit());
    }
}

/// Does `ask` and says what it ended with, and what was refused during it.
fn during(what: &str, ask: impl FnOnce() -> i64) -> i64 {
    LISTENS.store(true, Ordering::Relaxed);
    let ended = ask();
    LISTENS.store(false, Ordering::Relaxed);
    let heard = HEARD.lock().map(|mut heard| std::mem::take(&mut *heard));
    let heard = heard.unwrap_or_default();
    eprintln!("  {what}: {ended:#x}, after {} calls", heard.len());
    // Where it failed, what came last says more than what was refused long before.
    let last = match ended {
        0 => heard.len(),
        _ => heard.len().saturating_sub(80),
    };
    for (at, (is_refused, line)) in heard.iter().enumerate() {
        if *is_refused || at >= last {
            let mark = if *is_refused { "refused" } else { "       " };
            eprintln!("    {at:5} {mark} {line}");
        }
    }
    ended
}

fn last_error() -> i64 {
    i64::from(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1))
}

/// Opens the file at `path` and closes it again: 0, or why not.
fn open_file(path: PCWSTR, access: u32, share: u32, how: u32, flags: u32) -> i64 {
    // SAFETY: the path ends with a zero.
    unsafe {
        let file = CreateFileW(path, access, share, null(), how, flags, null_mut());
        if file == INVALID_HANDLE_VALUE {
            return last_error();
        }
        CloseHandle(file);
        0
    }
}

/// `IStorage`.
const STORAGE: GUID = GUID::from_u128(0x0000000b_0000_0000_c000_000000000046);

/// Closes a storage that was opened, and gives what opening it gave.
fn closed(answer: HRESULT, storage: *mut c_void) -> i64 {
    if !storage.is_null() {
        // SAFETY: an object of COM, whose only reference this takes.
        unsafe { drop(<windows::core::IUnknown as windows::core::Interface>::from_raw(storage)) };
    }
    i64::from(answer)
}

fn open_storage(path: PCWSTR, mode: u32) -> i64 {
    let mut storage = null_mut();
    // SAFETY: the path ends with a zero, and nothing else is given.
    let answer = unsafe {
        StgOpenStorageEx(
            path,
            mode,
            STGFMT_STORAGE,
            0,
            null_mut(),
            null_mut(),
            &STORAGE,
            &mut storage,
        )
    };
    closed(answer, storage)
}

fn make_storage(path: PCWSTR, mode: u32) -> i64 {
    let mut storage = null_mut();
    // SAFETY: the path ends with a zero or is null, for a name of the host's.
    let answer = unsafe {
        StgCreateStorageEx(
            path,
            mode,
            STGFMT_DOCFILE,
            0,
            null_mut(),
            null_mut(),
            &STORAGE,
            &mut storage,
        )
    };
    closed(answer, storage)
}

/// The host's own words for what it does with a package, up to the list of its properties.
fn log(path: &Path) {
    let Ok(bytes) = std::fs::read(path) else {
        return eprintln!("  the library wrote no log");
    };
    let units: Vec<u16> = (bytes.chunks_exact(2))
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let lines = text.lines().filter(|line| !line.contains("Property("));
    for line in lines.take(150) {
        eprintln!("    log {line}");
    }
}

/// Opens `package` in every way the library does, says how each went, and gives what the library
/// itself ended with. COM must be ready on this thread.
pub fn open(package: &Path) -> i64 {
    /// Everything it can say.
    const ALL_OF_IT: u32 = 0x3fff;
    /// Each line is written before it goes on.
    const AT_ONCE: u32 = 2;
    eprintln!("opening {} step by step:", package.display());
    let name = HSTRING::from(package);
    let path = name.as_ptr();
    let mut room = [0u16; 300];
    // SAFETY: the room is as long as said.
    let length = unsafe { GetTempPathW(room.len() as u32, room.as_mut_ptr()) } as usize;
    let temporary = String::from_utf16_lossy(&room[..length.min(room.len())]);
    eprintln!("  the folder for temporary files: {temporary:?}");
    start();

    let normal = FILE_ATTRIBUTE_NORMAL;
    let [read, write] = [GENERIC_READ, GENERIC_WRITE];
    let any = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let ways = [
        ("reading it, shared for reading", read, FILE_SHARE_READ),
        ("reading it, shared for all", read, any),
        ("reading it alone", read, 0),
        ("reading and writing it alone", read | write, 0),
    ];
    for (what, access, share) in ways {
        during(what, || {
            open_file(path, access, share, OPEN_EXISTING, normal)
        });
    }
    let ways = [
        (
            "its storage, shared for reading",
            STGM_READ | STGM_SHARE_DENY_WRITE,
        ),
        (
            "its storage, at once and shared for reading",
            STGM_READ | STGM_SHARE_DENY_WRITE | STGM_TRANSACTED,
        ),
        (
            "its storage, at once and shared for all",
            STGM_READ | STGM_SHARE_DENY_NONE | STGM_TRANSACTED,
        ),
        (
            "its storage, to change it alone",
            STGM_READWRITE | STGM_SHARE_EXCLUSIVE | STGM_TRANSACTED,
        ),
    ];
    for (what, mode) in ways {
        during(what, || open_storage(path, mode));
    }

    let folder = std::env::var("SystemRoot").unwrap_or_default();
    let folders = [
        temporary,
        format!(r"{folder}\Temp"),
        format!(r"{folder}\Installer"),
    ];
    for folder in folders {
        let there = HSTRING::from(folder.as_str());
        let mut made = [0u16; 300];
        during(&format!("a temporary file in {folder}"), || {
            // SAFETY: the texts end with a zero, and the room is as long as the host asks.
            match unsafe { GetTempFileNameW(there.as_ptr(), w!("dsw"), 0, made.as_mut_ptr()) } {
                0 => last_error(),
                _ => 0,
            }
        });
        if made[0] != 0 {
            let end = made.iter().position(|unit| *unit == 0).unwrap_or(0);
            let named = String::from_utf16_lossy(&made[..end]);
            let made = made.as_ptr();
            let alone = STGM_READWRITE | STGM_SHARE_EXCLUSIVE;
            let mode = STGM_CREATE | STGM_DELETEONRELEASE | STGM_TRANSACTED | alone;
            during("a storage in its place", || make_storage(made, mode));
            let flags = normal | FILE_FLAG_DELETE_ON_CLOSE;
            during("a file there that goes when it is closed", || {
                open_file(made, read | write, 0, CREATE_NEW, flags)
            });
            let _ = std::fs::remove_file(named);
        }
    }

    let written = std::env::temp_dir().join(format!("dsw-trace-{}.log", std::process::id()));
    let log_at = HSTRING::from(written.as_path());
    // SAFETY: the texts end with a zero, no window is named, and what is opened is closed.
    unsafe {
        MsiSetInternalUI(INSTALLUILEVEL_NONE, null_mut());
        eprintln!(
            "  the library's log: {}",
            MsiEnableLogW(ALL_OF_IT, log_at.as_ptr(), AT_ONCE)
        );
        let mut database = 0;
        during("its tables, by the library", || {
            i64::from(MsiOpenDatabaseW(path, null(), &mut database))
        });
        let mut session = 0;
        let ended = during("the package, by the library", || {
            i64::from(MsiOpenPackageExW(path, 1, &mut session))
        });
        MsiCloseHandle(session);
        let tables = HSTRING::from(format!("#{database}"));
        let mut session = 0;
        during("its open tables as a product, by the library", || {
            i64::from(MsiOpenPackageExW(tables.as_ptr(), 1, &mut session))
        });
        MsiCloseHandle(session);
        MsiCloseHandle(database);
        MsiEnableLogW(0, null(), 0);
        log(&written);
        let _ = std::fs::remove_file(&written);
        ended
    }
}
