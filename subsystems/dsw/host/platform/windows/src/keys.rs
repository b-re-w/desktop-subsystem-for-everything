//! The keys of an app, under one key of the user's own. The host's rules on them let in the user
//! and the app's container, and nobody else's.

use std::ptr::{null, null_mut};

use dsw_view::keys::FIRST;
use dsx_base::user::OwnedHandle;
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HANDLE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteTreeW, RegNotifyChangeKeyValue,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, REG_DWORD,
    REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_THREAD_AGNOSTIC, REG_OPTION_NON_VOLATILE,
    REG_OPTION_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::Threading::CreateEventW;

use crate::wide;

/// Who may use a thing of the host that programs inside use too, in the host's own words.
pub struct Rules(*mut core::ffi::c_void);

impl Rules {
    pub fn new(text: &str) -> Result<Rules, String> {
        let text = wide(text);
        let mut rules = null_mut();
        // SAFETY: the text ends with a zero, and the result is freed when this is dropped.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut rules,
                null_mut(),
            )
        };
        if made == 0 {
            return Err(crate::failed("writing who may use the app's keys"));
        }
        Ok(Rules(rules))
    }

    /// For calls that make a thing. It lives as long as this value.
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }
}

impl Drop for Rules {
    fn drop(&mut self) {
        // SAFETY: the host allocated it for this value.
        unsafe { LocalFree(self.0) };
    }
}

struct Key(HKEY);

// SAFETY: a handle of the kernel, which any thread may use.
unsafe impl Send for Key {}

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

fn create(path: &str, options: u32, rules: Option<&Rules>) -> Result<Key, String> {
    let letters = wide(path);
    let attributes = rules.map(Rules::attributes);
    let mut key = null_mut();
    // SAFETY: the path ends with a zero, and the rules outlive the call.
    let code = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            letters.as_ptr(),
            0,
            null(),
            options,
            KEY_ALL_ACCESS,
            attributes.as_ref().map_or(null(), |attributes| attributes),
            &mut key,
            null_mut(),
        )
    };
    check(&format!("making the key {path}"), code)?;
    Ok(Key(key))
}

/// Makes the key `path` of the user's for an app whose container is `container`.
pub fn make(path: &str, user: &str, container: &str) -> Result<(), String> {
    let rules = Rules::new(&format!(
        "D:P(A;CI;KA;;;SY)(A;CI;KA;;;{user})(A;CI;KA;;;{container})S:(ML;CI;NW;;;LW)"
    ))?;
    create(path, REG_OPTION_NON_VOLATILE, Some(&rules))?;
    for first in FIRST {
        create(&format!(r"{path}\{first}"), REG_OPTION_NON_VOLATILE, None)?;
    }
    Ok(())
}

/// Writes texts and numbers into the key `path` of the user's, which is made when it is not there.
pub fn write(path: &str, texts: &[(&str, &str)], numbers: &[(&str, u32)]) -> Result<(), String> {
    let key = create(path, REG_OPTION_NON_VOLATILE, None)?;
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

/// Removes the key `path` and all below it.
pub fn remove_one(path: &str) -> Result<(), String> {
    let letters = wide(path);
    // SAFETY: the path ends with a zero.
    let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, letters.as_ptr()) };
    if !matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        check(&format!("removing the key {path}"), code)?;
    }
    Ok(())
}

/// Removes the key `path` and all below it, and the one above when that leaves nothing in it.
pub fn remove(path: &str) -> Result<(), String> {
    remove_one(path)?;
    if let Some((above, _)) = path.rsplit_once('\\') {
        let above = wide(above);
        // SAFETY: the path ends with a zero. The host removes no key that has others in it, and
        // those of other apps stay so.
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, above.as_ptr()) };
    }
    Ok(())
}

/// Where the programs of one run write what they were refused, and an event for each time they do.
/// The key is gone when the host stops, if this program could not remove it.
pub struct Notes {
    path: String,
    key: Key,
    changed: OwnedHandle,
}

impl Notes {
    pub fn new(path: String) -> Result<Notes, String> {
        // SAFETY: an event of this process alone, which goes back by itself after each wait.
        let changed = unsafe { CreateEventW(null(), 0, 0, null()) };
        if changed.is_null() {
            return Err(crate::failed("making an event"));
        }
        let changed = OwnedHandle(changed);
        let key = create(&path, REG_OPTION_VOLATILE, None)?;
        Ok(Notes { path, key, changed })
    }

    pub fn event(&self) -> HANDLE {
        self.changed.0
    }

    /// Has the event set at the next change. What was written before is there to be read.
    pub fn listen(&self) -> Result<(), String> {
        // SAFETY: the key and the event are open as long as this value.
        let code = unsafe {
            RegNotifyChangeKeyValue(
                self.key.0,
                0,
                REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC,
                self.changed.0,
                1,
            )
        };
        check("listening to what the app is refused", code)
    }

    /// Whether the programs wrote the note `name`.
    pub fn has(&self, name: &str) -> bool {
        let name = wide(name);
        // SAFETY: the name ends with a zero; only whether it is there is asked.
        let code = unsafe {
            RegQueryValueExW(
                self.key.0,
                name.as_ptr(),
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        code == ERROR_SUCCESS
    }
}

impl Drop for Notes {
    fn drop(&mut self) {
        let path = wide(&self.path);
        // SAFETY: the path ends with a zero. A key left behind goes when the host stops.
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr()) };
    }
}
