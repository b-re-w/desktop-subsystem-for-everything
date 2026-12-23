//! A distribution's disk for all that changes, as it is before the guest first starts: a file of
//! zeros that takes no room on the host. The guest makes the file system in it.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// The most a distribution's data may grow to. The file takes room only for what is written, and
/// what the guest deletes gives the room back, so this is no reservation.
pub const LARGEST: u64 = 1 << 40;

/// Makes the disk at `path`, where nothing is yet.
pub fn make(path: &Path, size: u64) -> io::Result<()> {
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let made = without_room(&file).and_then(|()| file.set_len(size));
    if made.is_err() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    made
}

/// Has the host give the file room only for what is written to it, before it has a length:
/// Windows would take room for all of it.
#[cfg(windows)]
fn without_room(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let mut returned = 0;
    // SAFETY: the file is open for writing, and the call takes and gives no data.
    let done = unsafe {
        DeviceIoControl(
            file.as_raw_handle().cast(),
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    match done {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// These hosts give every file room only for what is written.
#[cfg(not(windows))]
fn without_room(_file: &File) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr2_a_blank_disk_is_never_made_over_a_users() {
        let path = std::env::temp_dir().join(format!("dsl-blank-{}.img", std::process::id()));
        make(&path, 1 << 30).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 1 << 30);
        assert_eq!(
            make(&path, 1 << 20).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 1 << 30);
        std::fs::remove_file(&path).unwrap();
    }
}
