//! Windows opens a file that is shared with nobody once at a time.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;

pub fn take(path: &Path) -> io::Result<Option<File>> {
    let opened = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(path);
    match opened {
        Ok(file) => Ok(Some(file)),
        Err(why) if why.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => Ok(None),
        Err(why) => Err(why),
    }
}
