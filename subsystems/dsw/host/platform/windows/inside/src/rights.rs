//! What an installer is told when it asks whether it may install.
//!
//! Most installers ask whether they run as an administrator before they do anything, and stop
//! when they do not. In the sandbox that right is needed for nothing: the folders and keys an
//! installer writes to are the app's own. So while an app is being installed, the answer is yes. The
//! program gets no right with the answer, and the app it installs is told the truth.

use std::ffi::c_void;

use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::HANDLE;

use crate::hook::{in_front, Hook};
use crate::told;

/// The group of administrators, `S-1-5-32-544`, as the host keeps it.
const ADMINISTRATORS: [u8; 16] = [1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0];

/// Whether a token has an administrator's rights, and how it came by them.
const ELEVATION_TYPE: i32 = 18;
const ELEVATION: i32 = 20;
/// `TokenElevationTypeFull`.
const FULL: u32 = 2;

fn installing() -> bool {
    told().is_some_and(|told| told.installing)
}

pub static HOOKS: [&Hook; 2] = [&CheckTokenMembership::HOOK, &GetTokenInformation::HOOK];

in_front! {
    fn CheckTokenMembership(token: HANDLE, group: *const c_void, is_member: *mut BOOL) -> BOOL {
        // SAFETY: the caller's own arguments; a group's identifier says its length in its second
        // byte, and one of this length is 16 bytes long.
        unsafe {
            let done = real(token, group, is_member);
            if done != 0 && installing() && !group.is_null() {
                let head = std::slice::from_raw_parts(group.cast::<u8>(), 2);
                if head == &ADMINISTRATORS[..2]
                    && std::slice::from_raw_parts(group.cast::<u8>(), 16) == ADMINISTRATORS
                {
                    *is_member = 1;
                }
            }
            done
        }
    }

    fn GetTokenInformation(
        token: HANDLE,
        class: i32,
        out: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> BOOL {
        // SAFETY: the caller's own arguments; both answers are one number, which was written.
        unsafe {
            let done = real(token, class, out, length, needed);
            if done != 0 && installing() {
                match class {
                    ELEVATION => out.cast::<u32>().write_unaligned(1),
                    ELEVATION_TYPE => out.cast::<u32>().write_unaligned(FULL),
                    _ => {}
                }
            }
            done
        }
    }
}
