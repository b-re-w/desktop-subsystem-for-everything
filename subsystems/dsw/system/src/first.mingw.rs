//! What a Windows computer says for the guest's disk: when it was started, how much room is left, and who has a file.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use dsw_volume::written::Start;
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemTimeOfDayInformation,
};
use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

/// What tells this start of the host from every other: when it was, whatever the clock was set to since.
pub(super) fn host_start() -> io::Result<Start> {
    /// When it was, the time now, the zone's distance, its number, nothing, how far the clock was set, and how long it slept.
    const WORDS: usize = 6;
    let mut told = [0i64; WORDS];
    // SAFETY: there is as much room as said.
    let status = unsafe {
        NtQuerySystemInformation(
            SystemTimeOfDayInformation,
            told.as_mut_ptr().cast(),
            size_of_val(&told) as u32,
            std::ptr::null_mut(),
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!("Windows says {status:#x}")));
    }
    let [when, _, _, _, set, _] = told;
    let mut start = [0; 16];
    start[..8].copy_from_slice(&when.wrapping_sub(set).to_le_bytes());
    // An empty one stands for none.
    start[15] = 1;
    Ok(start)
}

/// How much room is left on the disk with `folder`, which has what the guest writes.
pub(super) fn room_on_disk(folder: &Path) -> io::Result<u64> {
    let mut name: Vec<u16> = folder.to_string_lossy().encode_utf16().collect();
    name.push(0);
    let mut len = 0;
    // SAFETY: the name ends with a zero, and there is room for the one answer that is asked for.
    let done = unsafe {
        GetDiskFreeSpaceExW(
            name.as_ptr(),
            &mut len,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    match done {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(len),
    }
}

/// The file at `path`, which is made where there is none. Nobody else has it as long as it is open.
pub(super) fn alone(path: &Path) -> io::Result<File> {
    let mut how = OpenOptions::new();
    let how = how.read(true).write(true).create(true).truncate(false);
    how.share_mode(0).open(path)
}

/// Whether `why` says that somebody else has a file.
pub(super) fn is_in_use(why: &io::Error) -> bool {
    why.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32)
}
