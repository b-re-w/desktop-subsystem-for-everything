//! Folders and files.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::core::w;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, SetFileAttributesW, VerQueryValueW,
    FILE_ATTRIBUTE_NORMAL, VS_FIXEDFILEINFO,
};

use crate::cabinet;
use crate::install::{long_name, short_name, Installation};
use crate::msi::{wide, Result};

/// The attributes the system keeps of a file, which have the same numbers in a package: read only,
/// hidden, and the system's.
const KEPT: i32 = 1 | 2 | 4;
/// How the package has the file, when it is not as the others are.
const LOOSE: i32 = 0x2000;
const PACKED: i32 = 0x4000;
/// And how it has the others.
const SHORT_NAMES: i32 = 1;
const ALL_PACKED: i32 = 2;

struct File {
    key: String,
    directory: String,
    name: String,
    version: Option<[u16; 4]>,
    attributes: i32,
    number: i32,
}

impl Installation {
    pub fn make_folders(&self) -> Result<()> {
        for row in (self.database).table("CreateFolder", "Directory_ Component_")? {
            if self.component(&row.text(2)).is_some() {
                make_folder(Path::new(&self.session.target(&row.text(1))?))?;
            }
        }
        Ok(())
    }

    pub fn install_files(&self) -> Result<()> {
        let columns = "File Component_ FileName Version Attributes Sequence";
        let mut files = Vec::new();
        for row in self.database.table("File", columns)? {
            let Some(component) = self.component(&row.text(2)) else {
                continue;
            };
            files.push(File {
                key: row.text(1),
                directory: component.directory.clone(),
                name: row.text(3),
                version: version_of(&row.text(4)),
                attributes: row.number(5).unwrap_or(0),
                number: row.number(6).unwrap_or(0),
            });
        }
        let kind = self.session.kind_of_source();
        let is_packed = |file: &File| {
            file.attributes & PACKED != 0 || kind & ALL_PACKED != 0 && file.attributes & LOOSE == 0
        };
        let (packed, loose): (Vec<File>, Vec<File>) = files.into_iter().partition(is_packed);
        self.unpack_files(packed)?;
        if !loose.is_empty() {
            self.session.act("ResolveSource")?;
        }
        for file in &loose {
            let folder = self.session.source(&file.directory)?;
            let name = if kind & SHORT_NAMES != 0 {
                short_name(&file.name)
            } else {
                long_name(&file.name)
            };
            self.place(file, &Path::new(&folder).join(name), false)?;
        }
        Ok(())
    }

    /// Takes the files out of the cabinets, each of which says up to which file it goes.
    fn unpack_files(&self, mut files: Vec<File>) -> Result<()> {
        let mut media: Vec<(i32, String)> = (self.database)
            .table("Media", "LastSequence Cabinet")?
            .iter()
            .map(|row| (row.number(1).unwrap_or(0), row.text(2)))
            .collect();
        media.sort();
        for (last, cabinet) in media {
            let (here, later): (Vec<File>, Vec<File>) =
                files.into_iter().partition(|file| file.number <= last);
            files = later;
            if here.is_empty() {
                continue;
            }
            let path = match cabinet.strip_prefix('#') {
                Some(stream) => self.unpack("_Streams", stream, ".cab")?,
                None => Path::new(&self.package).with_file_name(&cabinet),
            };
            let places: HashMap<String, PathBuf> = here
                .iter()
                .map(|file| (file.key.clone(), self.temporary.path("")))
                .collect();
            cabinet::unpack(&path, &places)?;
            for file in &here {
                self.place(file, &places[&file.key], true)?;
            }
            if cabinet.starts_with('#') {
                let _ = fs::remove_file(&path);
            }
        }
        match files.first() {
            Some(file) => Err(format!("the package has no cabinet with {}", file.key)),
            None => Ok(()),
        }
    }

    /// Puts the file that is at `from` where it belongs, unless a newer one is there: the system's
    /// own are never replaced by older ones.
    fn place(&self, file: &File, from: &Path, moves: bool) -> Result<()> {
        let folder = self.session.target(&file.directory)?;
        let to = Path::new(&folder).join(long_name(&file.name));
        if !from.is_file() {
            return Err(format!(
                "{} is missing, which the package says it has at {}",
                file.key,
                from.display()
            ));
        }
        if file.version.is_some() && version_at(&to) >= file.version {
            return Ok(());
        }
        put(from, &to, moves)?;
        if file.attributes & KEPT != 0 {
            set_attributes(&to, (file.attributes & KEPT) as u32);
        }
        Ok(())
    }

    pub fn duplicate_files(&self) -> Result<()> {
        let columns = "Component_ File_ DestName DestFolder";
        for row in self.database.table("DuplicateFile", columns)? {
            let Some(component) = self.component(&row.text(1)) else {
                continue;
            };
            let Some(from) = self.installed_file(&row.text(2))? else {
                continue;
            };
            let named = row.text(4);
            let folder = if named.is_empty() {
                self.session.target(&component.directory)?
            } else {
                self.session.property(&named)
            };
            // A folder that was looked for and not found.
            if folder.is_empty() {
                continue;
            }
            let from = Path::new(&from);
            let name = row.text(3);
            let to = Path::new(&folder).join(match long_name(&name) {
                "" => from.file_name().unwrap_or_default().as_ref(),
                name => Path::new(name),
            });
            put(from, &to, false)?;
        }
        Ok(())
    }

    pub fn move_files(&self) -> Result<()> {
        let columns = "Component_ SourceName DestName SourceFolder DestFolder Options";
        for row in self.database.table("MoveFile", columns)? {
            if self.component(&row.text(1)).is_none() {
                continue;
            }
            let [from, to] = [4, 5].map(|field| self.session.property(&row.text(field)));
            if from.is_empty() || to.is_empty() {
                continue;
            }
            let (pattern, new_name) = (row.text(2), row.text(3));
            let new_name = long_name(&new_name);
            let moves = row.number(6).unwrap_or(0) & 1 != 0;
            // Without a name the folder's path is that of the file.
            let found: Vec<PathBuf> = if pattern.is_empty() {
                vec![PathBuf::from(from)]
            } else {
                let entries = fs::read_dir(&from).into_iter().flatten().flatten();
                entries
                    .filter(|entry| fits(&pattern, &entry.file_name().to_string_lossy()))
                    .map(|entry| entry.path())
                    .collect()
            };
            for file in found.iter().filter(|file| file.is_file()) {
                // A new name is for one file, and a pattern may find several.
                let name = if new_name.is_empty() || pattern.contains(['*', '?']) {
                    file.file_name().unwrap_or_default().as_ref()
                } else {
                    Path::new(new_name)
                };
                put(file, &Path::new(&to).join(name), moves)?;
            }
        }
        Ok(())
    }
}

fn make_folder(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|why| format!("making {}: {why}", path.display()))
}

fn set_attributes(path: &Path, attributes: u32) {
    let path = wide(&path.to_string_lossy());
    // SAFETY: the path ends with a zero.
    unsafe { SetFileAttributesW(path.as_ptr(), attributes) };
}

pub fn put(from: &Path, to: &Path, moves: bool) -> Result<()> {
    if let Some(folder) = to.parent() {
        make_folder(folder)?;
    }
    if to.is_file() {
        // One that may only be read is replaced as well.
        set_attributes(to, FILE_ATTRIBUTE_NORMAL);
    }
    if moves && fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to).map_err(|why| format!("writing {}: {why}", to.display()))?;
    if moves {
        let _ = fs::remove_file(from);
    }
    Ok(())
}

/// Whether `name` is one of those `pattern` stands for: `*` is any letters, and `?` is one.
fn fits(pattern: &str, name: &str) -> bool {
    fn fits(pattern: &[char], name: &[char]) -> bool {
        match (pattern.split_first(), name.split_first()) {
            (None, None) => true,
            (Some(('*', rest)), _) => (0..=name.len()).any(|at| fits(rest, &name[at..])),
            (Some(('?', rest)), Some((_, name))) => fits(rest, name),
            (Some((letter, rest)), Some((other, name))) => letter == other && fits(rest, name),
            _ => false,
        }
    }
    let letters = |text: &str| -> Vec<char> { text.to_lowercase().chars().collect() };
    pattern == "*.*" || fits(&letters(pattern), &letters(name))
}

/// The version `text` names. In place of one it may name another file of the package, which this one
/// goes with.
fn version_of(text: &str) -> Option<[u16; 4]> {
    let mut version = [0; 4];
    for (at, part) in text.split('.').enumerate() {
        *version.get_mut(at)? = part.trim().parse().ok()?;
    }
    Some(version)
}

fn version_at(path: &Path) -> Option<[u16; 4]> {
    let path = wide(&path.to_string_lossy());
    // SAFETY: the path ends with a zero, the room is as long as said, and what is found is in it.
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        let mut room = vec![0u64; (size as usize).div_ceil(8)];
        if size == 0 || GetFileVersionInfoW(path.as_ptr(), 0, size, room.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut found = null_mut();
        let mut length = 0;
        if VerQueryValueW(room.as_ptr().cast(), w!("\\"), &mut found, &mut length) == 0
            || (length as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let version = found.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        let (high, low) = (version.dwFileVersionMS, version.dwFileVersionLS);
        Some([
            (high >> 16) as u16,
            high as u16,
            (low >> 16) as u16,
            low as u16,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_an_older_file_replaces_no_newer_one() {
        assert_eq!(version_of("14.40.33810.0"), Some([14, 40, 33810, 0]));
        assert_eq!(version_of("2.1"), Some([2, 1, 0, 0]));
        assert!(version_of("14.9.0.0") < version_of("14.40.0.0"));
        assert_eq!(version_of(""), None);
        assert_eq!(version_of("app.exe"), None);
        let system = std::env::var("SystemRoot").unwrap();
        let there = version_at(&Path::new(&system).join(r"System32\kernel32.dll"));
        assert!(there >= version_of("10.0"), "{there:?}");
        assert_eq!(version_at(Path::new("nothing")), None);
    }

    #[test]
    fn w_fr11_a_pattern_finds_files_as_the_system_does() {
        assert!(fits("*.txt", "Read me.TXT"));
        assert!(fits("*.*", "LICENSE"));
        assert!(fits("a?c*", "abcdef"));
        assert!(!fits("*.txt", "a.txt.bak"));
        assert!(!fits("a?c", "ac"));
    }
}
