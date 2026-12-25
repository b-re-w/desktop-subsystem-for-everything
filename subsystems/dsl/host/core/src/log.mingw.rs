//! Windows: a process says which handles are its output and its errors.

use std::fs::File;
use std::io;
use std::os::windows::io::{FromRawHandle, IntoRawHandle};

use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Pipes::CreatePipe;

pub const NOWHERE: &str = "NUL";

/// The end that is read, and the one that is written to. No program that is started has either,
/// but as its output.
pub fn pipe() -> io::Result<(File, File)> {
    let (mut read, mut write) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: two places for the handles, which are this process's alone.
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 64 * 1024) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the two handles just made, each owned from here on.
    Ok(unsafe { (File::from_raw_handle(read), File::from_raw_handle(write)) })
}

pub fn say_to(file: File) -> io::Result<()> {
    // Open as long as the process runs.
    let file = file.into_raw_handle();
    for output in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: an open file that nothing closes.
        if unsafe { SetStdHandle(output, file) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
