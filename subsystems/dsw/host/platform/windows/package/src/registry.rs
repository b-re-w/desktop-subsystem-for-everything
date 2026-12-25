//! Keys and values, and what the system keeps beside them: variables, fonts and files of settings.

use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_WOW64_32KEY, KEY_WOW64_64KEY, KEY_WRITE, REG_BINARY,
    REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ, RRF_NOEXPAND, RRF_RT_ANY,
    RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
};
use windows_sys::Win32::System::WindowsProgramming::{
    GetPrivateProfileStringW, WritePrivateProfileStringW,
};

use crate::install::{long_name, Component, Installation};
use crate::msi::{said, wide, Result};

const CLASSES: &str = r"Software\Classes\";
const FONTS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
const VARIABLES: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
/// What stands between the texts of a value that has several.
const BETWEEN: &str = "[~]";

/// A value as the system keeps it: its kind, and its bytes.
#[derive(Debug, PartialEq, Eq)]
struct Value(u32, Vec<u8>);

impl Value {
    fn of_text(kind: u32, text: &str) -> Value {
        Value(kind, bytes_of(&wide(text)))
    }

    fn of_texts(texts: &[String]) -> Value {
        let letters: Vec<u16> = texts
            .iter()
            .filter(|text| !text.is_empty())
            .flat_map(|text| wide(text))
            .chain([0])
            .collect();
        Value(REG_MULTI_SZ, bytes_of(&letters))
    }

    fn texts(&self) -> Vec<String> {
        let letters: Vec<u16> = (self.1.chunks_exact(2))
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        letters
            .split(|letter| *letter == 0)
            .filter(|text| !text.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }
}

fn bytes_of(letters: &[u16]) -> Vec<u8> {
    letters
        .iter()
        .flat_map(|letter| letter.to_le_bytes())
        .collect()
}

/// A key a package names.
pub struct Key<'a> {
    pub root: HKEY,
    pub path: &'a str,
    /// Whether it is the one programs of 64 bits see.
    pub is_wide: bool,
}

impl Key<'_> {
    /// Makes the key, and gives it the value `name` when there is one.
    fn write(&self, name: Option<&str>, value: Option<&Value>) -> Result<()> {
        let failed = |code| format!("writing the key {}: {}", self.path, said(code));
        let path = wide(self.path);
        let name = name.map(wide);
        let view = if self.is_wide {
            KEY_WOW64_64KEY
        } else {
            KEY_WOW64_32KEY
        };
        let mut key = null_mut();
        // SAFETY: every text ends with a zero, and the bytes are as many as said.
        unsafe {
            let made = RegCreateKeyExW(
                self.root,
                path.as_ptr(),
                0,
                null(),
                0,
                KEY_WRITE | view,
                null(),
                &mut key,
                null_mut(),
            );
            if made != 0 {
                return Err(failed(made));
            }
            let written = value.map_or(0, |Value(kind, bytes)| {
                RegSetValueExW(
                    key,
                    name.as_ref().map_or(null(), |name| name.as_ptr()),
                    0,
                    *kind,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                )
            });
            RegCloseKey(key);
            if written != 0 {
                return Err(failed(written));
            }
        }
        Ok(())
    }

    pub fn write_text(&self, name: Option<&str>, text: &str) -> Result<()> {
        self.write(name, Some(&Value::of_text(REG_SZ, text)))
    }

    fn read(&self, name: Option<&str>) -> Option<Value> {
        let path = wide(self.path);
        let name = name.map(wide);
        let view = if self.is_wide {
            RRF_SUBKEY_WOW6464KEY
        } else {
            RRF_SUBKEY_WOW6432KEY
        };
        let mut room: Vec<u8> = Vec::new();
        loop {
            let mut kind = 0;
            let mut size = room.len() as u32;
            // SAFETY: both texts end with a zero, and the room is as long as said.
            let code = unsafe {
                RegGetValueW(
                    self.root,
                    path.as_ptr(),
                    name.as_ref().map_or(null(), |name| name.as_ptr()),
                    RRF_RT_ANY | RRF_NOEXPAND | view,
                    &mut kind,
                    if room.is_empty() {
                        null_mut()
                    } else {
                        room.as_mut_ptr().cast()
                    },
                    &mut size,
                )
            };
            if code != 0 && code != windows_sys::Win32::Foundation::ERROR_MORE_DATA {
                return None;
            }
            if size as usize <= room.len() || size == 0 {
                room.truncate(size as usize);
                return Some(Value(kind, room));
            }
            room = vec![0; size as usize];
        }
    }
}

/// The value a package writes as `text`: its first letters say of what kind it is.
fn value_of(
    text: &str,
    format: impl Fn(&str) -> Result<String>,
    before: impl FnOnce() -> Option<Value>,
) -> Result<Value> {
    let Some(rest) = text.strip_prefix('#') else {
        if !text.contains(BETWEEN) {
            return Ok(Value::of_text(REG_SZ, &format(text)?));
        }
        let parts = text.split(BETWEEN).map(&format);
        let mut texts = parts.collect::<Result<Vec<String>>>()?;
        // With nothing before the first or after the last, these go to those that are there.
        let (after, ahead) = (text.starts_with(BETWEEN), text.ends_with(BETWEEN));
        if after != ahead {
            let known = before().map(|value| value.texts()).unwrap_or_default();
            texts = if after {
                [known, texts].concat()
            } else {
                [texts, known].concat()
            };
        }
        return Ok(Value::of_texts(&texts));
    };
    let wrong = || format!("the package writes {text:?} to a key, which is no value");
    if rest.starts_with('#') {
        return Ok(Value::of_text(REG_SZ, &format(rest)?));
    }
    if let Some(rest) = rest.strip_prefix('%') {
        return Ok(Value::of_text(REG_EXPAND_SZ, &format(rest)?));
    }
    if let Some(rest) = rest.strip_prefix(['x', 'X']) {
        let digits = format(rest)?;
        // An odd one out is the last half of the first byte.
        let digits = "0".repeat(digits.len() % 2) + &digits;
        let bytes = (0..digits.len()).step_by(2);
        return bytes
            .map(|at| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok())
            .collect::<Option<Vec<u8>>>()
            .map(|bytes| Value(REG_BINARY, bytes))
            .ok_or_else(wrong);
    }
    let number: i64 = format(rest)?.trim().parse().map_err(|_| wrong())?;
    Ok(Value(REG_DWORD, (number as u32).to_le_bytes().into()))
}

/// What is asked of a variable by the marks before its name.
struct Variable<'a> {
    name: &'a str,
    of_everyone: bool,
    /// One that is there stays as it is.
    keeps: bool,
    /// It is only taken away, now.
    goes: bool,
}

impl Variable<'_> {
    fn read(text: &str) -> Variable<'_> {
        let name = text.trim_start_matches(['=', '+', '-', '!', '*']);
        let marks = &text[..text.len() - name.len()];
        Variable {
            name,
            of_everyone: marks.contains('*'),
            keeps: marks.contains('+') && !marks.contains('='),
            goes: marks.contains('!'),
        }
    }
}

/// `text` with what a variable says now where it asks for that.
fn joined(text: &str, now: &str) -> String {
    if now.is_empty() {
        return text.replace(BETWEEN, "").trim_matches(';').to_owned();
    }
    text.replace(BETWEEN, now)
}

impl Installation {
    pub fn write_registry(&self) -> Result<()> {
        let columns = "Root Key Name Value Component_";
        for row in self.database.table("Registry", columns)? {
            let Some(component) = self.component(&row.text(5)) else {
                continue;
            };
            let path = self.session.format(&row.text(2))?;
            let (root, path) = self.root(row.number(1).unwrap_or(-1), path);
            let key = Key {
                root,
                path: &path,
                is_wide: component.is_wide(),
            };
            let (name, value) = (row.text(3), row.text(4));
            if value.is_empty() && ["+", "-", "*"].contains(&name.as_str()) {
                if name != "-" {
                    key.write(None, None)?;
                }
                continue;
            }
            let name = self.session.format(&name)?;
            let name = (!name.is_empty()).then_some(name.as_str());
            if value.is_empty() && name.is_none() {
                key.write(None, None)?;
                continue;
            }
            let format = |text: &str| self.session.format(text);
            let value = value_of(&value, format, || key.read(name))?;
            key.write(name, Some(&value))?;
        }
        Ok(())
    }

    /// The key a package means by a number and a path.
    fn root(&self, number: i32, path: String) -> (HKEY, String) {
        match number {
            0 => (self.owner(), format!("{CLASSES}{path}")),
            1 => (HKEY_CURRENT_USER, path),
            2 => (HKEY_LOCAL_MACHINE, path),
            3 => (HKEY_USERS, path),
            _ => (self.owner(), path),
        }
    }

    /// The keys of everyone, or of this user, as the app is installed.
    fn owner(&self) -> HKEY {
        if self.for_everyone() {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        }
    }

    /// Writes a text to the key `path` of those that say what each kind of file and object is.
    pub fn write_class(
        &self,
        component: &Component,
        path: &str,
        name: Option<&str>,
        text: &str,
    ) -> Result<()> {
        Key {
            root: self.owner(),
            path: &format!("{CLASSES}{path}"),
            is_wide: component.is_wide(),
        }
        .write_text(name, text)
    }

    pub fn write_environment(&self) -> Result<()> {
        for row in self
            .database
            .table("Environment", "Name Value Component_")?
        {
            if self.component(&row.text(3)).is_none() {
                continue;
            }
            let text = self.session.format(&row.text(1))?;
            let variable = Variable::read(&text);
            let key = Key {
                root: if variable.of_everyone {
                    HKEY_LOCAL_MACHINE
                } else {
                    HKEY_CURRENT_USER
                },
                path: if variable.of_everyone {
                    VARIABLES
                } else {
                    "Environment"
                },
                is_wide: true,
            };
            let now = key.read(Some(variable.name));
            if variable.goes || variable.keeps && now.is_some() {
                continue;
            }
            let now = now.map(|value| value.texts().concat()).unwrap_or_default();
            // What stands for the value now is no name of the package's.
            let parts = row.text(2);
            let parts = parts.split(BETWEEN).map(|part| self.session.format(part));
            let text = joined(&parts.collect::<Result<Vec<_>>>()?.join(BETWEEN), &now);
            let kind = if text.contains('%') {
                REG_EXPAND_SZ
            } else {
                REG_SZ
            };
            key.write(Some(variable.name), Some(&Value::of_text(kind, &text)))?;
        }
        Ok(())
    }

    pub fn register_fonts(&self) -> Result<()> {
        for row in self.database.table("Font", "File_ FontTitle")? {
            let Some(path) = self.installed_file(&row.text(1))? else {
                continue;
            };
            let path = Path::new(&path);
            let title = match row.text(2) {
                title if !title.is_empty() => title,
                _ => {
                    let name = path.file_stem().unwrap_or_default();
                    format!("{} (TrueType)", name.to_string_lossy())
                }
            };
            Key {
                root: HKEY_LOCAL_MACHINE,
                path: FONTS,
                is_wide: true,
            }
            .write_text(Some(&title), &path.to_string_lossy())?;
        }
        Ok(())
    }

    pub fn write_ini(&self) -> Result<()> {
        let columns = "FileName DirProperty Section Key Value Action Component_";
        for row in self.database.table("IniFile", columns)? {
            if self.component(&row.text(7)).is_none() {
                continue;
            }
            let folder = match row.text(2) {
                named if !named.is_empty() => self.session.property(&named),
                _ => self.session.property("WindowsFolder"),
            };
            let name = row.text(1);
            let path = Path::new(&folder).join(self.session.format(long_name(&name))?);
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)
                    .map_err(|why| format!("making {}: {why}", folder.display()))?;
            }
            let [section, key, mut value] = [3, 4, 5].map(|at| self.session.format(&row.text(at)));
            let file = wide(&path.to_string_lossy());
            let (section, key) = (wide(&section?), wide(&key?));
            let now = read_setting(&file, &section, &key);
            match (row.number(6), &now) {
                // Only when it is not there.
                (Some(1), Some(_)) => continue,
                // One more of several.
                (Some(3), Some(now)) => {
                    value = value.map(|value| match now.split(',').any(|one| one == value) {
                        true => now.clone(),
                        false => format!("{now},{value}"),
                    })
                }
                _ => {}
            }
            let value = wide(&value?);
            // SAFETY: every text ends with a zero.
            let done = unsafe {
                WritePrivateProfileStringW(
                    section.as_ptr(),
                    key.as_ptr(),
                    value.as_ptr(),
                    file.as_ptr(),
                )
            };
            if done == 0 {
                let why = std::io::Error::last_os_error();
                return Err(format!("writing {}: {why}", path.display()));
            }
        }
        Ok(())
    }
}

fn read_setting(file: &[u16], section: &[u16], key: &[u16]) -> Option<String> {
    let mut room = vec![0u16; 1 << 15];
    // SAFETY: every text ends with a zero, and the room is as long as said.
    let length = unsafe {
        GetPrivateProfileStringW(
            section.as_ptr(),
            key.as_ptr(),
            null(),
            room.as_mut_ptr(),
            room.len() as u32,
            file.as_ptr(),
        )
    };
    (length > 0).then(|| String::from_utf16_lossy(&room[..length as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, before: &[&str]) -> Result<Value> {
        let format = |text: &str| Ok(text.replace("[N]", "7"));
        let before: Vec<String> = before.iter().map(|text| text.to_string()).collect();
        value_of(text, format, || {
            (!before.is_empty()).then(|| Value::of_texts(&before))
        })
    }

    #[test]
    fn w_fr11_a_value_of_a_package_is_of_the_kind_it_says() {
        assert_eq!(read("a[N]", &[]), Ok(Value::of_text(REG_SZ, "a7")));
        assert_eq!(read("##1", &[]), Ok(Value::of_text(REG_SZ, "#1")));
        assert_eq!(read("#%%a%", &[]), Ok(Value::of_text(REG_EXPAND_SZ, "%a%")));
        assert_eq!(read("#[N]", &[]), Ok(Value(REG_DWORD, vec![7, 0, 0, 0])));
        assert_eq!(read("#-1", &[]), Ok(Value(REG_DWORD, vec![255; 4])));
        assert_eq!(read("#x1ff", &[]), Ok(Value(REG_BINARY, vec![1, 255])));
        assert!(read("#none", &[]).is_err());
        assert!(read("#xy", &[]).is_err());
    }

    #[test]
    fn w_fr11_texts_of_a_package_go_to_those_that_are_there() {
        let texts = |text| read(text, &["old"]).unwrap().texts();
        assert_eq!(texts("a[~]b"), ["a", "b"]);
        assert_eq!(texts("[~]a[~]b[~]"), ["a", "b"]);
        assert_eq!(texts("[~]a"), ["old", "a"]);
        assert_eq!(texts("a[~]"), ["a", "old"]);
    }

    #[test]
    fn w_fr11_a_variable_keeps_what_a_package_adds_to() {
        assert_eq!(joined(r"[~];C:\App", r"C:\Old"), r"C:\Old;C:\App");
        assert_eq!(joined(r"C:\App;[~]", ""), r"C:\App");
        let path = Variable::read("=-*PATH");
        assert_eq!(path.name, "PATH");
        assert!(path.of_everyone && !path.keeps && !path.goes);
        assert!(Variable::read("+HOME").keeps);
        assert!(Variable::read("!OLD").goes);
    }
}
