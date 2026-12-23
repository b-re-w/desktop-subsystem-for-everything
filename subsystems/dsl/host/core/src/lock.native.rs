//! Linux and macOS lock an open file for one holder.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

pub fn take(path: &Path) -> io::Result<Option<File>> {
    // It closes when this process runs another program, so none keeps the lock for it.
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    // SAFETY: the file is open for the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    match io::Error::last_os_error() {
        why if why.kind() == io::ErrorKind::WouldBlock => Ok(None),
        why => Err(why),
    }
}
