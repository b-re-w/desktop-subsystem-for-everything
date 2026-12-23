//! Windows: a pseudo console, as Windows Terminal gives a program.

use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Console::{
    ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, COORD, HPCON,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, InitializeProcThreadAttributeList,
    UpdateProcThreadAttribute, WaitForSingleObject, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

pub struct Host {
    console: HPCON,
    process: OwnedHandle,
}

pub fn start(program: &Path, arguments: &[&str], rows: u16, cols: u16) -> (Host, File, File) {
    let ((typed, keys), (screen, shown)) = (pipe(), pipe());
    let mut console: HPCON = 0;
    // SAFETY: two open pipes the console keeps copies of, and a value to fill.
    let made = unsafe {
        CreatePseudoConsole(
            cells(rows, cols),
            typed.as_raw_handle(),
            shown.as_raw_handle(),
            0,
            &mut console,
        )
    };
    assert!(made >= 0, "the pseudo console: {made:#x}");
    let mut line: Vec<u16> = format!("\"{}\" {}", program.display(), arguments.join(" "))
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: the list is made in memory of the size it asked for, which outlives its use, and
    // every other pointer is to a value of this function's.
    let process = unsafe {
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut memory = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = memory.as_mut_ptr().cast();
        assert_ne!(InitializeProcThreadAttributeList(list, 1, 0, &mut size), 0);
        let given = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            console as *const _,
            size_of::<HPCON>(),
            null_mut(),
            null(),
        );
        assert_ne!(given, 0);
        let mut startup: STARTUPINFOEXW = std::mem::zeroed();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // No handles: the test's own, which may be pipes, are not the program's.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.lpAttributeList = list;
        let mut started = std::mem::zeroed();
        let done = CreateProcessW(
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT,
            null(),
            null(),
            &startup.StartupInfo,
            &mut started,
        );
        assert_ne!(done, 0, "{}", std::io::Error::last_os_error());
        drop(OwnedHandle::from_raw_handle(started.hThread));
        OwnedHandle::from_raw_handle(started.hProcess)
    };
    let host = Host { console, process };
    (host, File::from(keys), File::from(screen))
}

impl Host {
    pub fn resize(&mut self, rows: u16, cols: u16) {
        // SAFETY: a console that is open as long as this value is.
        assert!(unsafe { ResizePseudoConsole(self.console, cells(rows, cols)) } >= 0);
    }

    pub fn end(self) -> i32 {
        let mut code = 0;
        // SAFETY: an open process and a console, which is closed once.
        unsafe {
            WaitForSingleObject(self.process.as_raw_handle(), INFINITE);
            GetExitCodeProcess(self.process.as_raw_handle(), &mut code);
            ClosePseudoConsole(self.console);
        }
        code as i32
    }
}

fn cells(rows: u16, cols: u16) -> COORD {
    COORD {
        X: cols as i16,
        Y: rows as i16,
    }
}

/// A pipe's reading and writing end.
fn pipe() -> (OwnedHandle, OwnedHandle) {
    let (mut reads, mut writes) = (null_mut(), null_mut());
    // SAFETY: two handles to fill, each of which is then its value's own.
    unsafe {
        assert_ne!(CreatePipe(&mut reads, &mut writes, null(), 0), 0);
        (
            OwnedHandle::from_raw_handle(reads),
            OwnedHandle::from_raw_handle(writes),
        )
    }
}
