//! Linux and macOS: the output and the errors are the descriptors 1 and 2.

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;

pub const NOWHERE: &str = "/dev/null";

/// The end that is read, and the one that is written to. No program that is started has either,
/// but as its output.
pub fn pipe() -> io::Result<(File, File)> {
    let (read, write) = UnixStream::pair()?;
    Ok((OwnedFd::from(read).into(), OwnedFd::from(write).into()))
}

pub fn say_to(file: File) -> io::Result<()> {
    for output in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        // SAFETY: an open file, which takes the place of what the process had there.
        if unsafe { libc::dup2(file.as_raw_fd(), output) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
