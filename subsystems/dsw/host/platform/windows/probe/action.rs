//! What a package of the tests brings as a library: one function that finds out what is to do and
//! asks for it, and one that does it, as those of most packages work.
#![cfg(windows)]
#![allow(non_snake_case)]

use windows_sys::core::w;
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    MsiDoActionW, MsiGetPropertyW, MsiSetPropertyW, MSIHANDLE,
};

/// # Safety
///
/// `session` is a product's, open for as long as the call.
#[no_mangle]
pub unsafe extern "system" fn AskProbe(session: MSIHANDLE) -> u32 {
    // SAFETY: every text ends with a zero.
    unsafe {
        MsiSetPropertyW(session, w!("FOUND"), w!("pro"));
        MsiSetPropertyW(session, w!("DoProbe"), w!("probe"));
        MsiDoActionW(session, w!("DoProbe"))
    }
}

/// # Safety
///
/// As for [`AskProbe`].
#[no_mangle]
pub unsafe extern "system" fn DoProbe(session: MSIHANDLE) -> u32 {
    let mut told = [0u16; 64];
    let mut length = told.len() as u32;
    // SAFETY: the name ends with a zero, and the room is as long as said.
    let code = unsafe {
        MsiGetPropertyW(
            session,
            w!("CustomActionData"),
            told.as_mut_ptr(),
            &mut length,
        )
    };
    let told = String::from_utf16_lossy(&told[..(length as usize).min(told.len())]);
    // `ERROR_INSTALL_FAILURE`, as such a function says it.
    if code != 0 || std::fs::write(r"C:\Windows\dsw-probe.ini", told).is_err() {
        return 1603;
    }
    0
}
