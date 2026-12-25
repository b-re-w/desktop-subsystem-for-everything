//! The library each program of the sandbox is given before it runs.
//!
//! It puts itself in front of the functions by which a program names files, keys of the registry
//! and other programs, and changes the name to where the thing really is
//! ([`dsw_view`]); the host's own function then does the work. It keeps nobody out: a program
//! that calls the kernel past it meets the container, which lets it into nothing but the app's
//! own files and keys and the host's system.
//!
//! - [`nt`]: the kernel's structures and numbers that are needed here.
//! - [`hook`]: being in front of a function, and the way on to it.
//! - [`copies`]: starting programs of the folders the user opened to the app.
//! - [`files`]: files, by name.
//! - [`folders`]: a folder of the system together with what the app put there.
//! - [`offered`]: files of the folders the user opened to the app.
//! - [`keys`]: keys and values of the registry.
//! - [`programs`]: programs that a program inside starts.
//! - [`rights`]: what an installer is told when it asks whether it may install.
//! - [`refused`]: what no app of the sandbox can do, told to the host's program.
//! - [`titles`]: the names of the app's windows.
#![cfg(windows)]
// The names of the functions this library is in front of are the host's.
#![allow(non_snake_case)]

mod copies;
mod files;
mod folders;
mod hook;
mod keys;
mod nt;
mod offered;
mod programs;
mod refused;
mod rights;
mod titles;

use std::ffi::c_void;
use std::sync::OnceLock;

use dsw_view::told::Told;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

static TOLD: OnceLock<Told> = OnceLock::new();

/// What this program was told. Nothing asks before [`DllMain`] has read it.
fn told() -> Option<&'static Told> {
    TOLD.get()
}

/// Whether this is a program of 32 bits on a system of 64, whose folders and keys Windows keeps
/// apart. Windows on every processor DSW runs on is one of 64 bits.
const NARROW: bool = cfg!(target_pointer_width = "32");

/// # Safety
///
/// Called by the host's loader.
#[no_mangle]
pub unsafe extern "system" fn DllMain(_: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason != DLL_PROCESS_ATTACH {
        return 1;
    }
    // SAFETY: the process has one thread now, and these are made for this moment.
    unsafe {
        if dsw_detours::DetourIsHelperProcess() != 0 {
            return 1;
        }
        dsw_detours::DetourRestoreAfterWith();
        let mut size = 0;
        let text = dsw_detours::DetourFindPayloadEx(&dsw_detours::TOLD, &mut size);
        if text.is_null() {
            // Nobody but the sandbox starts a program with this library, and one that knows
            // nothing of its files must not run.
            return 0;
        }
        let text = std::slice::from_raw_parts(text.cast::<u8>(), size as usize);
        let Some(told) = std::str::from_utf8(text).ok().and_then(Told::read) else {
            return 0;
        };
        if TOLD.set(told).is_err() {
            return 0;
        }
        i32::from(hook::start())
    }
}
