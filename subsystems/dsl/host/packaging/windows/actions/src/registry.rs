//! The registry, as the actions of setup need it.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, RegDeleteKeyValueW, RegDeleteTreeW,
    RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE,
    REG_SZ, RRF_RT_REG_SZ,
};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn done(status: u32, what: &str) -> Result<(), String> {
    match status {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        status => Err(format!(
            "the registry's {what}: {}",
            std::io::Error::from_raw_os_error(status as i32)
        )),
    }
}

/// An open key.
pub struct Key(HKEY);

// The keys Windows opens by itself: closing one is nothing to it.
/// The computer's.
pub const COMPUTER: Key = Key(HKEY_LOCAL_MACHINE);
/// Each user's that is loaded, by the user's SID.
pub const USERS: Key = Key(HKEY_USERS);
/// This user's own.
pub const USER: Key = Key(HKEY_CURRENT_USER);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: open, and closed once; Windows refuses the handle of no key.
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    /// No key, in place of one that is to be closed.
    pub fn none() -> Key {
        Key(null_mut())
    }

    /// The key `path` below `root`, to read and to change; `None` when it is not there.
    pub fn open(root: &Key, path: &str) -> Result<Option<Key>, String> {
        Self::opened(root, path, KEY_READ | KEY_WRITE)
    }

    pub fn open_to_read(root: &Key, path: &str) -> Result<Option<Key>, String> {
        Self::opened(root, path, KEY_READ)
    }

    fn opened(root: &Key, path: &str, rights: u32) -> Result<Option<Key>, String> {
        let mut key = null_mut();
        let rights = rights | KEY_WOW64_64KEY;
        // SAFETY: NUL-terminated text and an out pointer.
        let status = unsafe { RegOpenKeyExW(root.0, wide(path).as_ptr(), 0, rights, &mut key) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        done(status, path)?;
        Ok(Some(Key(key)))
    }

    /// Makes the key `path` below `root`. `kind` says whether it lasts.
    pub fn make(root: &Key, path: &str, kind: u32) -> Result<Key, String> {
        let mut key = null_mut();
        // SAFETY: NUL-terminated text and an out pointer; the other places are optional.
        let status = unsafe {
            RegCreateKeyExW(
                root.0,
                wide(path).as_ptr(),
                0,
                null(),
                kind,
                KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                null(),
                &mut key,
                null_mut(),
            )
        };
        done(status, path)?;
        Ok(Key(key))
    }

    pub fn text(&self, name: &str) -> Option<String> {
        let name = wide(name);
        let mut bytes = 0;
        // SAFETY: with no room the call only says the size, in bytes.
        let sized = unsafe {
            RegGetValueW(
                self.0,
                null(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                &mut bytes,
            )
        };
        if sized != ERROR_SUCCESS {
            return None;
        }
        let mut text = vec![0u16; (bytes as usize).div_ceil(2)];
        // SAFETY: room of the size given.
        let read = unsafe {
            RegGetValueW(
                self.0,
                null(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                text.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        let length = text.iter().position(|&unit| unit == 0)?;
        (read == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..length]))
    }

    pub fn set_text(&self, name: &str, value: &str) -> Result<(), String> {
        let value = wide(value);
        // SAFETY: NUL-terminated text, and the size of the value in bytes.
        let status = unsafe {
            RegSetValueExW(
                self.0,
                wide(name).as_ptr(),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        done(status, name)
    }

    pub fn remove_own_value(&self, name: &str) -> Result<(), String> {
        // SAFETY: NUL-terminated text; no name below means the key itself.
        done(
            unsafe { RegDeleteKeyValueW(self.0, null(), wide(name).as_ptr()) },
            name,
        )
    }

    /// Removes the value `name` of the key `path` below this one.
    pub fn remove_value(&self, path: &str, name: &str) -> Result<(), String> {
        // SAFETY: NUL-terminated text.
        let status =
            unsafe { RegDeleteKeyValueW(self.0, wide(path).as_ptr(), wide(name).as_ptr()) };
        done(status, path)
    }

    /// Removes the key `path` below this one with all that is in it.
    pub fn remove_tree(&self, path: &str) -> Result<(), String> {
        // SAFETY: NUL-terminated text.
        done(unsafe { RegDeleteTreeW(self.0, wide(path).as_ptr()) }, path)
    }

    /// Removes the key `path` below this one if it is empty.
    pub fn remove_empty(&self, path: &str) {
        let is_empty = match Key::open_to_read(self, path) {
            Ok(Some(key)) => key.keys().is_empty() && key.values().is_empty(),
            _ => false,
        };
        if is_empty {
            // SAFETY: NUL-terminated text.
            unsafe { RegDeleteKeyExW(self.0, wide(path).as_ptr(), KEY_WOW64_64KEY, 0) };
        }
    }

    pub fn keys(&self) -> Vec<String> {
        self.names(|key, index, name, length| {
            // SAFETY: an open key and room of the length given; the other places are optional.
            unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    name,
                    length,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            }
        })
    }

    pub fn values(&self) -> Vec<String> {
        self.names(|key, index, name, length| {
            // SAFETY: as above.
            unsafe {
                RegEnumValueW(
                    key,
                    index,
                    name,
                    length,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            }
        })
    }

    fn names(&self, next: impl Fn(HKEY, u32, *mut u16, *mut u32) -> u32) -> Vec<String> {
        let mut names = Vec::new();
        // The longest name a value may have, and its end.
        let mut name = vec![0u16; 16384];
        loop {
            let mut length = name.len() as u32;
            let index = names.len() as u32;
            if next(self.0, index, name.as_mut_ptr(), &mut length) != ERROR_SUCCESS {
                return names;
            }
            names.push(String::from_utf16_lossy(&name[..length as usize]));
        }
    }
}
