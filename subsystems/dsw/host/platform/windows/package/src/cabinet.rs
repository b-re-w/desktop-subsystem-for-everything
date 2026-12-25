//! Taking files out of a cabinet, with the system's own reader.

use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupIterateCabinetW, FILEOP_DOIT, FILEOP_SKIP, FILEPATHS_W, FILE_IN_CABINET_INFO_W,
    SPFILENOTIFY_FILEEXTRACTED, SPFILENOTIFY_FILEINCABINET,
};

use crate::msi::Result;

/// Where each file goes, by its name in the cabinet.
type Places = HashMap<String, PathBuf>;

/// Writes those files of `cabinet` that have a place. A cabinet that goes on in another finds that
/// beside itself.
pub fn unpack(cabinet: &Path, places: &Places) -> Result<()> {
    let path: Vec<u16> = cabinet.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path ends with a zero, and the places outlive the call.
    let done = unsafe {
        SetupIterateCabinetW(
            path.as_ptr(),
            0,
            Some(on_notification),
            (&raw const *places).cast(),
        )
    };
    if done == 0 {
        let why = std::io::Error::last_os_error();
        return Err(format!("reading the cabinet {}: {why}", cabinet.display()));
    }
    Ok(())
}

/// Says where a file goes, and ends the call when one could not be written. Anything else the system
/// tells is answered with "no error": it goes on by itself.
unsafe extern "system" fn on_notification(
    places: *const c_void,
    notification: u32,
    told: usize,
    _: usize,
) -> u32 {
    // SAFETY: the system hands back what `unpack` gave it, and tells a structure of its own with
    // each of these two.
    unsafe {
        match notification {
            SPFILENOTIFY_FILEINCABINET => {
                let file = told as *mut FILE_IN_CABINET_INFO_W;
                let name = (&raw const (*file).NameInCabinet).read_unaligned();
                let length = (0..).take_while(|at| *name.add(*at) != 0).count();
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(name, length));
                let Some(place) = (*places.cast::<Places>()).get(&name) else {
                    return FILEOP_SKIP;
                };
                // The places are in this program's own folder, whose path is short enough.
                let room = (&raw mut (*file).FullTargetName).cast::<u16>();
                let letters = place.as_os_str().encode_wide().take(259).chain([0]);
                for (at, letter) in letters.enumerate() {
                    room.add(at).write_unaligned(letter);
                }
                FILEOP_DOIT
            }
            SPFILENOTIFY_FILEEXTRACTED => {
                (&raw const (*(told as *const FILEPATHS_W)).Win32Error).read_unaligned()
            }
            _ => 0,
        }
    }
}
