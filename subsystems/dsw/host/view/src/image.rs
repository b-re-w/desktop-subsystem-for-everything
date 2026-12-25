//! Which libraries a program names in its import table.
//!
//! The host loads those before any code of ours runs in the new process, by the paths they have
//! for the kernel. So those that are beside the program must be where the program is.

use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};

/// More of either than any program has: a file that says so is none.
const MOST_SECTIONS: u16 = 96;
const MOST_LIBRARIES: usize = 4096;
/// The longest name of a file.
const LONGEST_NAME: usize = 256;

/// A part of the file and where it is once it is loaded.
struct Section {
    address: u32,
    length: u32,
    at: u32,
}

fn broken() -> Error {
    Error::new(ErrorKind::InvalidData, "this is no program for this system")
}

fn bytes<const N: usize>(file: &mut (impl Read + Seek), at: u64) -> Result<[u8; N]> {
    let mut room = [0; N];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut room)?;
    Ok(room)
}

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Where the header of `file` is, and the header.
fn head(file: &mut (impl Read + Seek)) -> Result<(u64, [u8; 24])> {
    let dos: [u8; 64] = bytes(file, 0)?;
    let start = u64::from(word(&dos, 60));
    let head: [u8; 24] = bytes(file, start)?;
    if &dos[..2] != b"MZ" || &head[..4] != b"PE\0\0" {
        return Err(broken());
    }
    Ok((start, head))
}

/// Whether the program in `file` is one of windows, and not of a terminal.
pub fn has_windows(file: &mut (impl Read + Seek)) -> Result<bool> {
    const WINDOWS: u16 = 2;
    let (start, _) = head(file)?;
    // In the same place for both sizes.
    Ok(half(&bytes::<2>(file, start + 24 + 68)?, 0) == WINDOWS)
}

/// The names of the libraries `file` imports, as they are written in it.
pub fn imports(file: &mut (impl Read + Seek)) -> Result<Vec<String>> {
    let (start, head) = head(file)?;
    let (count, options) = (half(&head, 6), u64::from(half(&head, 20)));
    if count > MOST_SECTIONS {
        return Err(broken());
    }
    // The list of tables is further on in a program of 64 bits.
    let tables = match half(&bytes::<2>(file, start + 24)?, 0) {
        0x10b => 96,
        0x20b => 112,
        _ => return Err(broken()),
    };
    if options < tables + 16 {
        return Ok(Vec::new());
    }
    // The second table is that of the imports.
    let table = word(&bytes::<4>(file, start + 24 + tables + 8)?, 0);
    if table == 0 {
        return Ok(Vec::new());
    }
    let mut sections = Vec::new();
    for index in 0..u64::from(count) {
        let section: [u8; 40] = bytes(file, start + 24 + options + index * 40)?;
        sections.push(Section {
            address: word(&section, 12),
            length: word(&section, 16),
            at: word(&section, 20),
        });
    }
    let place = |address: u32| {
        sections
            .iter()
            .find(|section| {
                address >= section.address && address - section.address < section.length
            })
            .map(|section| u64::from(section.at) + u64::from(address - section.address))
            .ok_or_else(broken)
    };
    let first = place(table)?;
    let mut names = Vec::new();
    for index in 0..MOST_LIBRARIES as u64 {
        let entry: [u8; 20] = bytes(file, first + index * 20)?;
        let name = word(&entry, 12);
        if name == 0 {
            return Ok(names);
        }
        file.seek(SeekFrom::Start(place(name)?))?;
        let mut letters = Vec::new();
        file.by_ref()
            .take(LONGEST_NAME as u64)
            .read_to_end(&mut letters)?;
        let end = letters
            .iter()
            .position(|letter| *letter == 0)
            .ok_or_else(broken)?;
        names.push(String::from_utf8_lossy(&letters[..end]).into_owned());
    }
    Err(broken())
}

/// What a program is loaded with, by the names in its folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    /// Those that are there, the program first.
    pub there: Vec<String>,
    /// Those that are not: the system's own, for the most part.
    pub missing: Vec<String>,
}

/// The files beside the program `name` that it is loaded with: the libraries it names, those these
/// name, and its manifest, which says which versions of libraries it wants. `open` opens a file of
/// the program's folder, and gives `None` for one that is not there.
pub fn loaded_with<F: Read + Seek>(name: &str, mut open: impl FnMut(&str) -> Option<F>) -> Loaded {
    let mut found = vec![name.to_owned()];
    let mut missing: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some(name) = found.get(at) {
        at += 1;
        // What cannot be read is told of when the program is started.
        let names = open(name)
            .and_then(|mut file| imports(&mut file).ok())
            .unwrap_or_default();
        for name in names {
            let is_name = !name.is_empty() && !name.contains(['\\', '/', ':']);
            let mut known = found.iter().chain(&missing);
            if !is_name || known.any(|known| crate::paths::same(known, &name)) {
                continue;
            }
            match open(&name) {
                Some(_) => found.push(name),
                None => missing.push(name),
            }
        }
    }
    let manifest = format!("{name}.manifest");
    match open(&manifest) {
        Some(_) => found.push(manifest),
        None => missing.push(manifest),
    }
    Loaded {
        there: found,
        missing,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// A program with one section that holds its imports.
    fn program(narrow: bool, imports: &[&str]) -> Vec<u8> {
        let (magic, tables, options) = if narrow {
            (0x10b_u16, 96, 224)
        } else {
            (0x20b, 112, 240)
        };
        let mut file = vec![0u8; 0x400];
        file[..2].copy_from_slice(b"MZ");
        file[60] = 64;
        file[64..68].copy_from_slice(b"PE\0\0");
        file[70] = 1;
        file[84..86].copy_from_slice(&(options as u16).to_le_bytes());
        file[88..90].copy_from_slice(&magic.to_le_bytes());
        let mut write = |at: usize, value: u32| {
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        write(88 + tables + 8, 0x1000);
        let section = 88 + options;
        write(section + 12, 0x1000);
        write(section + 16, 0x1000);
        write(section + 20, 0x400);
        let mut data = vec![0u8; (imports.len() + 1) * 20];
        for (index, name) in imports.iter().enumerate() {
            let address = 0x1000 + data.len() as u32;
            data[index * 20 + 12..][..4].copy_from_slice(&address.to_le_bytes());
            data.extend_from_slice(name.as_bytes());
            data.push(0);
        }
        file.extend_from_slice(&data);
        file
    }

    #[test]
    fn w_fr11_the_libraries_a_program_names_are_found_for_both_sizes() {
        for narrow in [false, true] {
            let file = program(narrow, &["KERNEL32.dll", "own.dll"]);
            let names = imports(&mut Cursor::new(file)).unwrap();
            assert_eq!(names, ["KERNEL32.dll", "own.dll"]);
            let mut file = program(narrow, &[]);
            assert!(!has_windows(&mut Cursor::new(&file)).unwrap());
            file[88 + 68] = 2;
            assert!(has_windows(&mut Cursor::new(&file)).unwrap());
            assert!(imports(&mut Cursor::new(program(narrow, &[])))
                .unwrap()
                .is_empty());
        }
    }

    #[test]
    fn w_fr11_a_file_that_is_no_program_or_is_cut_off_is_an_error() {
        let whole = program(false, &["a.dll"]);
        for length in [0, 10, 70, 200, 0x400, 0x410] {
            assert!(
                imports(&mut Cursor::new(&whole[..length])).is_err(),
                "{length}"
            );
        }
        let mut other = whole.clone();
        other[0] = b'Z';
        assert!(imports(&mut Cursor::new(other)).is_err());
    }

    #[test]
    fn w_fr11_a_program_is_loaded_with_what_is_beside_it() {
        let folder = [
            ("app.exe", program(false, &["KERNEL32.dll", "One.dll"])),
            ("one.dll", program(false, &["two.dll", "app.exe"])),
            ("two.dll", program(false, &["one.dll", r"..\out.dll"])),
            ("three.dll", program(false, &[])),
            ("app.exe.manifest", b"<assembly/>".to_vec()),
        ];
        let open = |name: &str| {
            let file = folder
                .iter()
                .find(|(known, _)| crate::paths::same(known, name));
            file.map(|(_, file)| Cursor::new(file.clone()))
        };
        let loaded = loaded_with("app.exe", open);
        let there = ["app.exe", "One.dll", "two.dll", "app.exe.manifest"];
        assert_eq!(loaded.there, there);
        assert_eq!(loaded.missing, ["KERNEL32.dll"]);
    }
}
