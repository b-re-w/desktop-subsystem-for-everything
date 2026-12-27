use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Storage::FileSystem::{
    FileBasicInfo, FileIdInfo, FileStandardInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO,
    FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_STANDARD_INFO,
};

fn ask<T: Default>(file: &File, what: FILE_INFO_BY_HANDLE_CLASS) -> io::Result<T> {
    let mut told = T::default();
    // SAFETY: the handle is open as long as `file` is, and the room is as long as said.
    let done = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            what,
            (&raw mut told).cast(),
            size_of::<T>() as u32,
        )
    };
    match done {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(told),
    }
}

pub(super) fn of(file: &File) -> io::Result<String> {
    let id: FILE_ID_INFO = ask(file, FileIdInfo)?;
    let times: FILE_BASIC_INFO = ask(file, FileBasicInfo)?;
    let lens: FILE_STANDARD_INFO = ask(file, FileStandardInfo)?;
    Ok(format!(
        "{:x}-{:x}-{:x}-{:x}-{:x}",
        id.VolumeSerialNumber,
        u128::from_le_bytes(id.FileId.Identifier),
        lens.EndOfFile,
        times.LastWriteTime,
        times.ChangeTime
    ))
}
