//! What a host with the calls of Unix says for the guest's disk: when it was started, how much room is left, and who has a
//! file.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use dsw_volume::written::Start;

/// What tells this start of the host from every other. Linux has a new number for each.
pub(super) fn host_start() -> io::Result<Start> {
    let text = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let digits: String = text.chars().filter(char::is_ascii_hexdigit).collect();
    let number = u128::from_str_radix(&digits, 16);
    // An empty one stands for none.
    let number = number.ok().filter(|number| *number != 0);
    let number = number.ok_or_else(|| io::Error::other("the number of this start is none"))?;
    Ok(number.to_le_bytes())
}

/// How much room is left on the disk with `folder`, which has what the guest writes.
pub(super) fn room_on_disk(folder: &Path) -> io::Result<u64> {
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes())?;
    // SAFETY: zeros are a value of the structure.
    let mut told: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a text that ends with a zero, and room for the answer.
    match unsafe { libc::statvfs(path.as_ptr(), &mut told) } {
        // What the system keeps for itself is not counted. How wide the numbers are differs from host to host.
        #[allow(clippy::unnecessary_cast)]
        0 => Ok((told.f_bavail as u64).saturating_mul(told.f_frsize as u64)),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The file at `path`, which is made where there is none. Nobody else gets it this way as long as it is open, and the host
/// gives it back when this program ends, however that does.
pub(super) fn alone(path: &Path) -> io::Result<File> {
    let mut how = OpenOptions::new();
    let file = how
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    // SAFETY: the file is open.
    match unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
        0 => Ok(file),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Whether `why` says that somebody else has a file.
pub(super) fn is_in_use(why: &io::Error) -> bool {
    why.kind() == io::ErrorKind::WouldBlock
}
