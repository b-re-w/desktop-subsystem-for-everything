//! The room a file takes, as NTFS counts it.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{GetLastError, SetLastError, NO_ERROR};
use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, INVALID_FILE_SIZE};

pub fn allocated(path: &Path) -> io::Result<u64> {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    // SAFETY: a NUL-terminated path and an out value, which outlive the call.
    let (low, error) = unsafe {
        SetLastError(NO_ERROR);
        let low = GetCompressedFileSizeW(name.as_ptr(), &mut high);
        (low, GetLastError())
    };
    // That may also be the low half of a size.
    if low == INVALID_FILE_SIZE && error != NO_ERROR {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    Ok(u64::from(high) << 32 | u64::from(low))
}
