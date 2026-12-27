//! The dialog for what failed where no terminal shows it.

use std::ptr::null_mut;

use windows_sys::core::w;
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

use crate::wide;

/// Says `why` something failed.
pub fn tell(why: &str) {
    let why = wide(why);
    // SAFETY: both texts end with a zero.
    unsafe { MessageBoxW(null_mut(), why.as_ptr(), w!("DSW"), MB_OK | MB_ICONERROR) };
}
