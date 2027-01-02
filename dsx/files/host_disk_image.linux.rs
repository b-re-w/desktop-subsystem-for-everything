//! The file of an image on a host whose kernel is Linux, Android's too.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

/// Locks the open file for as long as it is open, against other programs that lock it: another DSL, and
/// `losetup` or qemu. Linux keeps no others from it.
fn lock(file: &File, written: bool) -> Result<()> {
    let how = if written {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    // SAFETY: an open file.
    match unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } {
        0 => Ok(()),
        _ => Err(match Error::last_os_error() {
            why if why.kind() == ErrorKind::WouldBlock => {
                Error::new(ErrorKind::ResourceBusy, "another program uses it")
            }
            why => why,
        }),
    }
}

pub(in super::super) fn open_image(path: &Path, written: bool) -> Result<File> {
    let open = |flags| {
        let mut how = OpenOptions::new();
        how.read(true).write(written);
        // A pipe would otherwise wait for its other end.
        how.custom_flags(flags | libc::O_NONBLOCK).open(path)
    };
    // Past the host's cache where its file system takes the sectors that the disk has. What the guest reads
    // is in memory once then.
    #[repr(align(4096))]
    struct Sector([u8; crate::disk_image::SECTOR as usize]);
    let mut first = Sector([0; crate::disk_image::SECTOR as usize]);
    let file = match open(libc::O_DIRECT) {
        Ok(file) if file.read_at(&mut first.0, 0).is_ok() => file,
        _ => open(0)?,
    };
    if !file.metadata()?.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    lock(&file, written)?;
    Ok(file)
}
