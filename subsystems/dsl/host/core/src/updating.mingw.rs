//! Setup's word is a key that is gone once Windows starts again.

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_WOW64_64KEY,
};

/// The key of DSL's installation, below the computer's.
pub const KEY: &str = r"SOFTWARE\thisisthepy\DSL";
/// The key below it that is there while setup holds DSL back.
pub const HELD: &str = "Updating";

pub fn is_held() -> bool {
    let path: Vec<u16> = format!(r"{KEY}\{HELD}").encode_utf16().chain([0]).collect();
    let mut key = std::ptr::null_mut();
    let rights = KEY_QUERY_VALUE | KEY_WOW64_64KEY;
    // SAFETY: NUL-terminated text and an out pointer; an opened key is closed once.
    unsafe {
        let found = RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, rights, &mut key);
        if found == ERROR_SUCCESS {
            RegCloseKey(key);
        }
        found == ERROR_SUCCESS
    }
}
