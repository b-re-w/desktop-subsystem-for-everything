use std::fs::File;
use std::io::{Error, Result};
use std::os::windows::io::AsRawHandle;
use std::ptr::null;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
    PAGE_READONLY,
};

pub(super) struct View {
    base: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

// SAFETY: the memory is only read, and is there until this goes.
unsafe impl Send for View {}
// SAFETY: as above.
unsafe impl Sync for View {}

impl View {
    pub(super) fn of(file: &File, len: usize) -> Result<Self> {
        // SAFETY: the file is open for as long as the call; the rest are plain values.
        let section = unsafe {
            CreateFileMappingW(file.as_raw_handle(), null(), PAGE_READONLY, 0, 0, null())
        };
        if section.is_null() {
            return Err(Error::last_os_error());
        }
        // SAFETY: a new view anywhere the host chooses, of a section that is at least as long.
        let base = unsafe { MapViewOfFile(section, FILE_MAP_READ, 0, 0, len) };
        let why = Error::last_os_error();
        // SAFETY: the handle is this function's own. A view keeps the section by itself.
        unsafe { CloseHandle(section) };
        match base.Value.is_null() {
            true => Err(why),
            false => Ok(Self { base, len }),
        }
    }

    pub(super) fn bytes(&self) -> &[u8] {
        // SAFETY: the view is there as long as this is, and nobody changes what it shows.
        unsafe { std::slice::from_raw_parts(self.base.Value.cast(), self.len) }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: the view is this value's own.
        unsafe { UnmapViewOfFile(self.base) };
    }
}
