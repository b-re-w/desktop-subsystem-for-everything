//! Windows: a held file is of one process, so the service writes down which kernel it started.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};

use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, INFINITE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};

use crate::layout;
use crate::lock::Lock;

/// The program that `process` runs.
fn program_of(process: &OwnedHandle) -> Option<PathBuf> {
    let mut name = vec![0u16; 32 << 10];
    let mut length = name.len() as u32;
    // SAFETY: a live process, and room of the length given.
    let told = unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, name.as_mut_ptr(), &mut length)
    };
    (told != 0).then(|| OsString::from_wide(&name[..length as usize]).into())
}

/// Whether the kernel of a service that crashed still runs, or did until now with `wait`.
pub fn kernel_left(state: &Path, wait: bool) -> io::Result<bool> {
    let Ok(written) = std::fs::read_to_string(layout::kernel_process(state)) else {
        return Ok(false);
    };
    let Some((id, program)) = written.split_once(' ') else {
        return Ok(false);
    };
    let Ok(id) = id.parse() else {
        return Ok(false);
    };
    let rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: gives a handle of this process's own, or none.
    let process = unsafe { OpenProcess(rights, 0, id) };
    if process.is_null() {
        return Ok(false);
    }
    // SAFETY: just opened, and nobody else has it.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    // Windows gives the number of a process that ended to another one.
    if program_of(&process).as_deref() != Some(Path::new(program)) {
        return Ok(false);
    }
    // SAFETY: a live handle that may be waited on.
    match unsafe { WaitForSingleObject(process.as_raw_handle(), if wait { INFINITE } else { 0 }) } {
        WAIT_OBJECT_0 => Ok(false),
        WAIT_TIMEOUT => Ok(true),
        _ => Err(io::Error::last_os_error()),
    }
}

pub fn start(_lock: &Lock, state: &Path, kernel: &mut Command) -> io::Result<Child> {
    let child = kernel.spawn()?;
    // SAFETY: the child's own handle, which is only looked at here.
    let process =
        std::mem::ManuallyDrop::new(unsafe { OwnedHandle::from_raw_handle(child.as_raw_handle()) });
    if let Some(program) = program_of(&process) {
        let text = format!("{} {}", child.id(), program.display());
        std::fs::write(layout::kernel_process(state), text)?;
    }
    Ok(child)
}

pub fn how_ended(status: ExitStatus) -> String {
    status.to_string()
}
