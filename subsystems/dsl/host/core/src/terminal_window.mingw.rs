//! Windows: a console program that is started with a console of its own opens in the terminal
//! program that the user chose as the default one.

use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null;

use dsx_process::terminal::command_line;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, CREATE_NEW_CONSOLE, PROCESS_INFORMATION, STARTUPINFOW,
};

pub fn open(program: &Path, state: &Path, id: &str) -> Result<(), String> {
    let words = std::iter::once(program.to_owned()).chain(super::words(state, id));
    let words: Vec<String> = words
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let mut line: Vec<u16> = command_line(&words).encode_utf16().chain([0]).collect();
    // SAFETY: the line ends with a NUL and outlives the call, as the two structures of these sizes
    // do, for which zeros stand for nothing given; the two handles are new and nobody else's.
    unsafe {
        // Without handles in it the program has those of its new console. The standard library
        // would hand it this program's, which are the settings app's pipes.
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = size_of::<STARTUPINFOW>() as u32;
        let mut started: PROCESS_INFORMATION = std::mem::zeroed();
        let done = CreateProcessW(
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NEW_CONSOLE,
            null(),
            null(),
            &startup,
            &mut started,
        );
        if done == 0 {
            let why = std::io::Error::last_os_error();
            return Err(format!("{}: {why}", program.display()));
        }
        drop(OwnedHandle::from_raw_handle(started.hThread));
        drop(OwnedHandle::from_raw_handle(started.hProcess));
    }
    Ok(())
}
