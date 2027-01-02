//! Files in memory that this process shares with a guest process, whose length nobody changes.
//!
//! A guest process has a descriptor of its own of each file it shares with the kernel's process,
//! and nothing tells the two processes' rights to the file apart: whoever may write it may also
//! cut it short. A process that touches a page past the end of a file it has mapped is ended by
//! the host, so a guest process could end the kernel's, and every guest process with it. The host
//! keeps a file's length for good once it is sealed, whoever asks for another.

use std::ffi::CStr;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// A new file of `len` bytes of zeros that exists only in memory, and is `len` bytes for as long
/// as anything holds it. It has no name in any file system (`name` is for whoever looks at the
/// process), and is closed in a program this process starts. With `run`, a mapping of it may hold
/// code.
pub fn fixed_file(name: &CStr, len: u64, run: bool) -> Result<OwnedFd> {
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    // That it may hold code is said outright where the host knows the flag. A host from before the
    // flag refuses it and allows code anyway.
    let said = if run { flags | libc::MFD_EXEC } else { flags };
    // SAFETY: the name is a string that ends in a zero byte; the flags are plain values.
    let mut file = unsafe { libc::memfd_create(name.as_ptr(), said) };
    if file < 0 && said != flags && Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
        // SAFETY: as above.
        file = unsafe { libc::memfd_create(name.as_ptr(), flags) };
    }
    if file < 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: made just now, and this function's own.
    let file = unsafe { OwnedFd::from_raw_fd(file) };
    sized(&file, len)?;
    seal(&file, LENGTH)?;
    Ok(file)
}

/// The file's length stays, and no other seal comes: the last one keeps the others as they are.
const LENGTH: libc::c_int = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

/// With [`LENGTH`], nobody writes the file any more but through the mappings that it has by then, whichever
/// descriptor of it they have: no write, no new mapping that may write, and no hole.
#[cfg(any(target_os = "android", test))]
pub(crate) const WRITERS: libc::c_int = LENGTH | libc::F_SEAL_FUTURE_WRITE;

fn sized(file: &OwnedFd, len: u64) -> Result<()> {
    let len = libc::off_t::try_from(len).map_err(|_| ErrorKind::InvalidInput)?;
    // SAFETY: the descriptor is open; the call takes plain values.
    match unsafe { libc::ftruncate(file.as_raw_fd(), len) } {
        0 => Ok(()),
        _ => Err(Error::last_os_error()),
    }
}

/// Seals `file`, which takes no seal after `seals`.
pub(crate) fn seal(file: &OwnedFd, seals: libc::c_int) -> Result<()> {
    // SAFETY: the descriptor is open; the call takes plain values.
    match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) } {
        -1 => Err(Error::last_os_error()),
        _ => Ok(()),
    }
}

/// As [`fixed_file`], but that the caller seals it ([`seal`]) before anybody else has it.
#[cfg(any(target_os = "android", test))]
pub(crate) fn unsealed(name: &CStr, len: u64) -> Result<OwnedFd> {
    // SAFETY: the name is a string that ends in a zero byte; the flags are plain values.
    let file =
        unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if file < 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: made just now, and this function's own.
    let file = unsafe { OwnedFd::from_raw_fd(file) };
    sized(&file, len)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapped(file: &OwnedFd, access: libc::c_int) -> Result<*mut u8> {
        // SAFETY: a new shared mapping of one page of the file, wherever the host chooses.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                4096,
                access,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        match at {
            libc::MAP_FAILED => Err(Error::last_os_error()),
            at => Ok(at.cast()),
        }
    }

    /// Where the host opens no file in memory anew, as Android does for an app, whoever is lent one has the
    /// owner's own opening of it. The owner goes on writing and nobody else begins to.
    #[test]
    fn x_fr4_a_file_lent_to_be_read_takes_no_writer_after_its_owner() {
        let file = unsealed(c"lent", 8192).unwrap();
        let owner = mapped(&file, libc::PROT_READ | libc::PROT_WRITE).unwrap();
        seal(&file, WRITERS).unwrap();
        let given = file.try_clone().unwrap();

        let refused = |done: bool, what: &str| {
            assert!(!done, "{what} was let through");
            assert_eq!(
                Error::last_os_error().raw_os_error(),
                Some(libc::EPERM),
                "{what}"
            );
        };
        let fd = given.as_raw_fd();
        // SAFETY: plain calls on an open descriptor, and bytes of a constant.
        unsafe {
            refused(libc::write(fd, c"a".as_ptr().cast(), 1) >= 0, "a write");
            let hole = libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE;
            refused(libc::fallocate(fd, hole, 0, 4096) == 0, "a hole");
            refused(libc::ftruncate(fd, 0) == 0, "another length");
            refused(
                libc::fcntl(fd, libc::F_ADD_SEALS, libc::F_SEAL_WRITE) == 0,
                "one more seal",
            );
        }
        let writes = mapped(&given, libc::PROT_READ | libc::PROT_WRITE);
        assert_eq!(writes.unwrap_err().raw_os_error(), Some(libc::EPERM));

        let reader = mapped(&given, libc::PROT_READ).unwrap();
        // SAFETY: both pages are mapped above and stay until the end of the test; a mapping made to read
        // alone may not be made to write.
        unsafe {
            let more = libc::PROT_READ | libc::PROT_WRITE;
            assert_ne!(libc::mprotect(reader.cast(), 4096, more), 0);
            owner.write_volatile(7);
            assert_eq!(reader.read_volatile(), 7);
            libc::munmap(owner.cast(), 4096);
            libc::munmap(reader.cast(), 4096);
        }
    }
}
