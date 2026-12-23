//! Windows: a process says which handles are its output and its errors.

use std::fs::File;
use std::io;
use std::os::windows::io::IntoRawHandle;

use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};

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
