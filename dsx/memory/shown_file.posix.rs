use std::fs::File;
use std::io::{Error, Result};
use std::os::fd::AsRawFd;
use std::ptr::null_mut;

pub(super) struct View {
    base: *mut libc::c_void,
    len: usize,
}

// SAFETY: the memory is only read, and is there until this goes.
unsafe impl Send for View {}
// SAFETY: as above.
unsafe impl Sync for View {}

impl View {
    pub(super) fn of(file: &File, len: usize) -> Result<Self> {
        // SAFETY: a new mapping anywhere the host chooses; nothing of this process is touched.
        let base = unsafe {
            libc::mmap(
                null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        match base == libc::MAP_FAILED {
            true => Err(Error::last_os_error()),
            false => Ok(Self { base, len }),
        }
    }

    pub(super) fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is there as long as this is, and nobody changes what it shows.
        unsafe { std::slice::from_raw_parts(self.base.cast(), self.len) }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: the mapping is this value's own.
        unsafe { libc::munmap(self.base, self.len) };
    }
}
