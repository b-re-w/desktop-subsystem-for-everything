//! What this Windows computer is.

use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemWindowsDirectoryW, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, IsWow64Process2, SetPriorityClass, PROCESS_MODE_BACKGROUND_BEGIN,
};

use crate::source::{Facts, Windows};

const ABOUT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A short text that the system says of itself. Every user may read these.
fn said(name: &str) -> Option<String> {
    let mut room = [0u16; 128];
    let mut size = size_of_val(&room) as u32;
    // SAFETY: both names end with a zero, and the room is as long as said.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(ABOUT).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            room.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let end = room.iter().position(|unit| *unit == 0)?;
    (code == 0).then(|| String::from_utf16_lossy(&room[..end]))
}

/// The folder of the system, also where a user of a shared computer is shown another one.
fn folder() -> Option<PathBuf> {
    let mut room = [0u16; 1024];
    // SAFETY: the room is as long as said.
    let len = unsafe { GetSystemWindowsDirectoryW(room.as_mut_ptr(), room.len() as u32) };
    let path = room.get(..len as usize).filter(|path| !path.is_empty())?;
    Some(String::from_utf16_lossy(path).into())
}

fn processor() -> String {
    let (mut program, mut computer) = (0, 0);
    // SAFETY: room for both numbers, and the handle is this process's own.
    let asked = unsafe { IsWow64Process2(GetCurrentProcess(), &mut program, &mut computer) };
    match computer {
        IMAGE_FILE_MACHINE_AMD64 if asked != 0 => "x86_64".to_owned(),
        IMAGE_FILE_MACHINE_ARM64 if asked != 0 => "aarch64".to_owned(),
        _ => std::env::consts::ARCH.to_owned(),
    }
}

/// Has this process work in the background, as the host calls it.
pub fn go_behind() -> std::io::Result<()> {
    // SAFETY: plain values, and the handle is this process's own.
    match unsafe { SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN) } {
        0 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

pub fn facts() -> Facts {
    let windows = said("CurrentBuildNumber").zip(folder());
    Facts {
        windows: windows.map(|(build, folder)| Windows {
            build,
            name: said("DisplayVersion").unwrap_or_else(|| "a release without a name".to_owned()),
            kind: said("InstallationType").unwrap_or_default(),
            edition: said("EditionID").unwrap_or_default(),
            folder,
        }),
        processor: processor(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr4_this_computer_says_what_it_is() {
        let facts = facts();
        let windows = facts.windows.unwrap();
        assert!(windows.build.parse::<u32>().is_ok() && !windows.kind.is_empty());
        assert!(!windows.edition.is_empty());
        assert!(windows.folder.join("System32").is_dir());
        assert!(["x86_64", "aarch64"].contains(&&*facts.processor));
    }
}
