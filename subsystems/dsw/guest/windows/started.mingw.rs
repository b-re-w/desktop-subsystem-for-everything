//! What the host said in the words of this start, and the scale that a user's session is drawn at, as Windows keeps it.

#![allow(dead_code)] // The service and the agent each use a part of it.

use std::ptr::{null, null_mut};

use windows_sys::core::w;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows_sys::Win32::Globalization::{GetSystemDefaultLangID, GetSystemDefaultUILanguage};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES,
    TOKEN_PRIVILEGES,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, RegLoadKeyW, RegSetKeyValueW, RegUnLoadKeyW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, HKEY_USERS, REG_DWORD, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The words that this start was given.
pub fn words() -> Option<String> {
    let mut text = vec![0u16; 4096];
    let mut len = (text.len() * 2) as u32;
    // SAFETY: names that end with a zero, and as much room as said.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control"),
            w!("SystemStartOptions"),
            RRF_RT_REG_SZ,
            null_mut(),
            text.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if read != ERROR_SUCCESS {
        return None;
    }
    text.truncate(len as usize / 2);
    let text = String::from_utf16_lossy(&text);
    Some(text.trim_end_matches('\0').to_owned())
}

/// The languages that somebody types in here by default.
pub fn languages() -> Vec<u16> {
    // SAFETY: only questions.
    let mut all = unsafe { vec![GetSystemDefaultLangID(), GetSystemDefaultUILanguage()] };
    all.dedup();
    all
}

/// The settings of the user that this program is of.
pub fn whose() -> HKEY {
    HKEY_CURRENT_USER
}

/// Has the sessions of the user whose settings are `user` be drawn at `dpi` from their next log on. These are the two values
/// that Windows' documentation names for it.
pub fn draw_at(user: HKEY, dpi: u32) -> bool {
    let set = |name: *const u16, number: u32| {
        // SAFETY: names that end with a zero, and a number of the kind and the length that are said.
        let done = unsafe {
            let desktop = w!(r"Control Panel\Desktop");
            let data = (&raw const number).cast();
            RegSetKeyValueW(user, desktop, name, REG_DWORD, data, 4)
        };
        done == ERROR_SUCCESS
    };
    set(w!("LogPixels"), dpi) && set(w!("Win8DpiScaling"), u32::from(dpi != 96))
}

/// Gives this process a right that it has and does not use yet.
fn uses(right: *const u16) {
    let mut token: HANDLE = null_mut();
    let mut rights = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        ..Default::default()
    };
    rights.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    // SAFETY: this process's own token, which is closed once, and structures of the kinds said.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) != 0 {
            LookupPrivilegeValueW(null(), right, &mut rights.Privileges[0].Luid);
            AdjustTokenPrivileges(token, 0, &rights, 0, null_mut(), null_mut());
            windows_sys::Win32::Foundation::CloseHandle(token);
        }
    }
}

/// Has everybody who logs on for the first time begin at `dpi`. Nobody may be logging on meanwhile: the first start does it.
pub fn new_users_draw_at(dpi: u32) -> Result<(), String> {
    for right in [w!("SeRestorePrivilege"), w!("SeBackupPrivilege")] {
        uses(right);
    }
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    let (name, file) = (
        wide("DswNewUser"),
        format!(r"{drive}\Users\Default\NTUSER.DAT"),
    );
    let failed = |what: &str, why: u32| {
        let why = std::io::Error::from_raw_os_error(why as i32);
        Err(format!("{what} the settings of new users: {why}"))
    };
    // SAFETY: names that end with a zero. The key is there until it is taken away again below.
    unsafe {
        let loaded = RegLoadKeyW(HKEY_USERS, name.as_ptr(), wide(&file).as_ptr());
        if loaded != ERROR_SUCCESS {
            return failed("opening", loaded);
        }
        let mut is_done = true;
        for (value, number) in [("LogPixels", dpi), ("Win8DpiScaling", u32::from(dpi != 96))] {
            let desktop = wide(r"DswNewUser\Control Panel\Desktop");
            let (value, data) = (wide(value), (&raw const number).cast());
            let set = RegSetKeyValueW(
                HKEY_USERS,
                desktop.as_ptr(),
                value.as_ptr(),
                REG_DWORD,
                data,
                4,
            );
            is_done &= set == ERROR_SUCCESS;
        }
        let unloaded = RegUnLoadKeyW(HKEY_USERS, name.as_ptr());
        match (is_done, unloaded) {
            (true, ERROR_SUCCESS) => Ok(()),
            (false, _) => Err("the scale was not written for new users".to_owned()),
            (_, why) => failed("closing", why),
        }
    }
}
