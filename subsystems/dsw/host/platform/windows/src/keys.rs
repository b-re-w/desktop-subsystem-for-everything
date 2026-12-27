//! The user's keys of the registry that the desktop reads: its list of installed apps, and what it keeps of
//! the programs a user started.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegEnumKeyExW, RegEnumValueW,
    RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, KEY_READ, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};

use crate::wide;

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle is this value's own.
        unsafe { RegCloseKey(self.0) };
    }
}

fn check(doing: &str, code: u32) -> Result<(), String> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        let why = std::io::Error::from_raw_os_error(code as i32);
        Err(format!("{doing}: {why}"))
    }
}

fn create(path: &str) -> Result<Key, String> {
    let letters = wide(path);
    let mut key = null_mut();
    // SAFETY: the path ends with a zero.
    let code = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            letters.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_ALL_ACCESS,
            null(),
            &mut key,
            null_mut(),
        )
    };
    check(&format!("making the key {path}"), code)?;
    Ok(Key(key))
}

/// Writes texts and numbers into the key `path` of the user's, which is made when it is not there.
pub fn write(path: &str, texts: &[(&str, &str)], numbers: &[(&str, u32)]) -> Result<(), String> {
    let key = create(path)?;
    let set = |name: &str, kind: u32, bytes: &[u8]| {
        let letters = wide(name);
        // SAFETY: the name ends with a zero, and the value is as long as said.
        let code = unsafe {
            RegSetValueExW(
                key.0,
                letters.as_ptr(),
                0,
                kind,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        };
        check(&format!("writing {name} into the key {path}"), code)
    };
    for (name, text) in texts {
        let bytes: Vec<u8> = wide(text).into_iter().flat_map(u16::to_le_bytes).collect();
        set(name, REG_SZ, &bytes)?;
    }
    for (name, number) in numbers {
        set(name, REG_DWORD, &number.to_le_bytes())?;
    }
    Ok(())
}

/// The user's key `path`, or `None` when there is none.
fn open(path: &str) -> Result<Option<Key>, String> {
    let letters = wide(path);
    let mut key = null_mut();
    // SAFETY: the path ends with a zero.
    let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, letters.as_ptr(), 0, KEY_READ, &mut key) };
    if matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    check(&format!("opening the key {path}"), code)?;
    Ok(Some(Key(key)))
}

/// Goes through what a key has: `next` is given which one, and room for its name with how long that
/// is.
fn names(mut next: impl FnMut(u32, *mut u16, &mut u32) -> u32) -> Result<Vec<String>, String> {
    /// The longest name of a value, with the zero after it. Those of keys are shorter.
    const LONGEST: usize = 16384;
    let mut room = vec![0u16; LONGEST];
    let mut names = Vec::new();
    loop {
        let mut length = LONGEST as u32;
        let code = next(names.len() as u32, room.as_mut_ptr(), &mut length);
        if code == ERROR_NO_MORE_ITEMS {
            return Ok(names);
        }
        check("going through a key", code)?;
        names.push(String::from_utf16_lossy(&room[..length as usize]));
    }
}

/// The names of the keys right below the user's key `path`.
pub fn below(path: &str) -> Result<Vec<String>, String> {
    let Some(key) = open(path)? else {
        return Ok(Vec::new());
    };
    names(|at, name, length| {
        let (kind, size) = (null_mut(), null_mut());
        // SAFETY: the key is open, and the room is as long as said.
        unsafe { RegEnumKeyExW(key.0, at, name, length, null(), kind, size, null_mut()) }
    })
}

/// The names of the values of the user's key `path`.
pub fn values(path: &str) -> Result<Vec<String>, String> {
    let Some(key) = open(path)? else {
        return Ok(Vec::new());
    };
    names(|at, name, length| {
        let none = null_mut;
        // SAFETY: the key is open, and the room is as long as said.
        unsafe { RegEnumValueW(key.0, at, name, length, null(), none(), null_mut(), none()) }
    })
}

/// Removes the values of the user's key `path` whose names `is_one` says.
pub fn remove_values(path: &str, is_one: impl Fn(&str) -> bool) -> Result<(), String> {
    let names = values(path)?;
    for name in names.iter().filter(|name| is_one(name)) {
        let (path, name) = (wide(path), wide(name));
        // SAFETY: both texts end with a zero.
        let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr()) };
        if code != ERROR_FILE_NOT_FOUND {
            check("removing a value", code)?;
        }
    }
    Ok(())
}

/// Removes the key `path` and all below it.
pub fn remove(path: &str) -> Result<(), String> {
    let letters = wide(path);
    // SAFETY: the path ends with a zero.
    let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, letters.as_ptr()) };
    if !matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        check(&format!("removing the key {path}"), code)?;
    }
    Ok(())
}
