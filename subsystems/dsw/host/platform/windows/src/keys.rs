//! The keys of an app, under one key of the user's own. The host's rules on them let in the user
//! and the app's container, and nobody else's.

use std::ptr::{null, null_mut};

use dsw_view::keys::FIRST;
use dsx_base::user::OwnedHandle;
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND,
    ERROR_SUCCESS, ERROR_UNSUPPORTED_TYPE, HANDLE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW, RegEnumKeyExW,
    RegEnumValueW, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, KEY_READ, REG_DWORD, REG_EXPAND_SZ,
    REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_THREAD_AGNOSTIC, REG_OPTION_NON_VOLATILE,
    REG_OPTION_VOLATILE, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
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

/// The key `path` below `root`, or `None` when there is none.
fn open(root: HKEY, path: &str, access: u32) -> Result<Option<Key>, String> {
    let letters = wide(path);
    let mut key = null_mut();
    // SAFETY: the path ends with a zero.
    let code = unsafe { RegOpenKeyExW(root, letters.as_ptr(), 0, access, &mut key) };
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

/// The names of the keys right below the key `path`.
pub(crate) fn below(root: HKEY, path: &str) -> Result<Vec<String>, String> {
    let Some(key) = open(root, path, KEY_READ)? else {
        return Ok(Vec::new());
    };
    names(|at, name, length| {
        let (kind, size) = (null_mut(), null_mut());
        // SAFETY: the key is open, and the room is as long as said.
        unsafe { RegEnumKeyExW(key.0, at, name, length, null(), kind, size, null_mut()) }
    })
}

/// The names of the values of the key `path`.
pub(crate) fn values(root: HKEY, path: &str) -> Result<Vec<String>, String> {
    let Some(key) = open(root, path, KEY_READ)? else {
        return Ok(Vec::new());
    };
    names(|at, name, length| {
        let none = null_mut;
        // SAFETY: the key is open, and the room is as long as said.
        unsafe { RegEnumValueW(key.0, at, name, length, null(), none(), null_mut(), none()) }
    })
}

/// Removes the values of the user's key `path` whose names `is_one` says.
pub(crate) fn remove_values(path: &str, is_one: impl Fn(&str) -> bool) -> Result<(), String> {
    let names = values(HKEY_CURRENT_USER, path)?;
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

/// A text a key has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Text {
    pub name: String,
    pub text: String,
    /// Whether it names variables whose values are meant.
    pub expands: bool,
}

/// The texts of the key `path`. One that is not there has none.
pub(crate) fn texts(root: HKEY, path: &str) -> Result<Vec<Text>, String> {
    let mut texts = Vec::new();
    let letters = wide(path);
    for name in values(root, path)? {
        let own = wide(&name);
        let read = |kind: &mut u32, room: *mut u16, size: &mut u32| {
            const KINDS: u32 = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
            // SAFETY: both texts end with a zero, and the room is null or as long as said.
            unsafe {
                RegGetValueW(
                    root,
                    letters.as_ptr(),
                    own.as_ptr(),
                    KINDS,
                    kind,
                    room.cast(),
                    size,
                )
            }
        };
        let (mut kind, mut size) = (0, 0);
        let mut room = Vec::new();
        // The value may grow between the two calls.
        let code = loop {
            let code = read(&mut kind, null_mut(), &mut size);
            if code != ERROR_SUCCESS {
                break code;
            }
            room = vec![0u16; size.div_ceil(2) as usize];
            let code = read(&mut kind, room.as_mut_ptr(), &mut size);
            if code != ERROR_MORE_DATA {
                break code;
            }
        };
        // One of another kind is no text, and one that is gone is none any more.
        if matches!(code, ERROR_UNSUPPORTED_TYPE | ERROR_FILE_NOT_FOUND) {
            continue;
        }
        check(&format!("reading {name} of the key {path}"), code)?;
        let length = room.iter().position(|unit| *unit == 0);
        texts.push(Text {
            name,
            text: String::from_utf16_lossy(&room[..length.unwrap_or(room.len())]),
            expands: kind == REG_EXPAND_SZ,
        });
    }
    Ok(texts)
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
