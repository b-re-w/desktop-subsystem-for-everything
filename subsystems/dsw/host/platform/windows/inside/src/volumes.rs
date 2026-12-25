//! What a drive is formatted with, and its name and number.
//!
//! The root of a drive is a folder of the app's in here ([`dsw_view::files`]), or not there at all
//! before the app has put anything on that drive. The host says of the one that it is no root and of
//! the other that it is not found. An installer that asks what the drive can do then takes the least,
//! such as names of eight letters, and gives up. The app's files of every drive are on one volume,
//! so that one answers for each drive the host has.

use std::os::windows::io::AsRawHandle;

use dsw_view::told::Told;
use windows_sys::core::{BOOL, PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;

use crate::files::open_to_look;
use crate::hook::{in_front, Hook};
use crate::programs::{full, text};
use crate::told;

pub static HOOKS: [&Hook; 1] = [&GetVolumeInformationW::HOOK];

/// Whether `root` is the root of a drive the host has, or names none and the program is on one.
unsafe fn is_drive(told: &Told, root: PCWSTR) -> bool {
    // SAFETY: the caller's text, which is null or ends with a zero.
    let Some(named) = (unsafe { text(root) }).or_else(|| full(r"\")) else {
        return false;
    };
    let path = named.strip_prefix(r"\\?\").unwrap_or(&named);
    let Some(drive) = path.strip_suffix(r":\") else {
        return false;
    };
    (told.drives.iter()).any(|(there, _)| drive.eq_ignore_ascii_case(&there.to_string()))
}

in_front! {
    fn GetVolumeInformationW(
        root: PCWSTR,
        name: PWSTR,
        name_room: u32,
        number: *mut u32,
        longest: *mut u32,
        marks: *mut u32,
        system: PWSTR,
        system_room: u32,
    ) -> BOOL {
        // SAFETY: the caller's own arguments, and a file that is open during the call.
        unsafe {
            let done = real(
                root, name, name_room, number, longest, marks, system, system_room,
            );
            if done != 0 {
                return done;
            }
            let why = GetLastError();
            let own = told().filter(|told| is_drive(told, root));
            let Some(folder) = own.and_then(|told| open_to_look(&told.files).ok()) else {
                SetLastError(why);
                return done;
            };
            GetVolumeInformationByHandleW(
                folder.as_raw_handle(),
                name,
                name_room,
                number,
                longest,
                marks,
                system,
                system_room,
            )
        }
    }
}
