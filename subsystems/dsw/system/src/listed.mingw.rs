//! The files of this computer's own system, as the guest's disk is made of them: their names, how they are, and what they
//! hold, read where they are. Nothing of them is copied, and nothing here writes.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use dsw_volume::table::Table;
use dsw_volume::tree::{Contents, Name, Node, Times, Tree, Which, TOP};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_FILES};
use windows_sys::Win32::Security::{
    GetKernelObjectSecurity, DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION,
    LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    FileBasicInfo, FileIdBothDirectoryInfo, FileIdInfo, FileStandardInfo,
    GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_BOTH_DIR_INFO, FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO,
    READ_CONTROL,
};

/// The folders of the system whose files a guest's disk has.
pub const FOLDERS: [&str; 6] = [
    "System32",
    "SysWOW64",
    "WinSxS",
    "Fonts",
    "INF",
    "SystemApps",
];

/// What in them is this computer's and its users', and no guest is given: the settings, the journals and what was done.
const OF_THIS_COMPUTER: [&str; 11] = [
    r"system32\config",
    r"system32\logfiles",
    r"system32\winevt",
    r"system32\sru",
    r"system32\spool",
    r"system32\tasks",
    r"system32\wdi",
    r"system32\wbem\repository",
    r"system32\microsoft\protect",
    r"syswow64\config",
    r"winsxs\temp",
];

/// What was found.
pub struct Listed {
    pub tree: Tree,
    /// What was left out, and why.
    pub left_out: Vec<(PathBuf, String)>,
}

/// One that is in a folder.
struct Seen {
    name: String,
    /// The same for each name of a file.
    id: u64,
    node: Node,
}

fn open(path: &Path, access: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

fn ask<T: Default>(file: &File, what: FILE_INFO_BY_HANDLE_CLASS) -> io::Result<T> {
    let mut told = T::default();
    // SAFETY: the handle is open as long as `file` is, and the room is as long as said.
    let done = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            what,
            (&raw mut told).cast(),
            size_of::<T>() as u32,
        )
    };
    match done {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(told),
    }
}

/// Who may do what with `file`.
fn rights(file: &File) -> io::Result<Vec<u8>> {
    const WHAT: u32 = OWNER_SECURITY_INFORMATION
        | GROUP_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | LABEL_SECURITY_INFORMATION;
    // Most are shorter. The words are for their place alone.
    let mut room = vec![0u32; 256];
    loop {
        let len = (room.len() * 4) as u32;
        let mut needed = 0;
        // SAFETY: the handle is open, and there is as much room as said.
        let done = unsafe {
            GetKernelObjectSecurity(
                file.as_raw_handle(),
                WHAT,
                room.as_mut_ptr().cast::<c_void>(),
                len,
                &mut needed,
            )
        };
        if done != 0 {
            let bytes: Vec<u8> = room.iter().flat_map(|word| word.to_le_bytes()).collect();
            return Ok(bytes[..len_of_rights(&bytes)].to_vec());
        }
        let why = io::Error::last_os_error();
        if why.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || needed <= len {
            return Err(why);
        }
        room.resize(needed.div_ceil(4) as usize, 0);
    }
}

/// How long the rights at the beginning of `bytes` are, whose parts are named by where they are in it.
fn len_of_rights(bytes: &[u8]) -> usize {
    let at = |place: usize| u32::from_le_bytes([0, 1, 2, 3].map(|index| bytes[place + index]));
    let mut end = 20;
    for place in [4, 8] {
        let owner = at(place) as usize;
        if owner != 0 {
            end = end.max(owner + 8 + usize::from(bytes[owner + 1]) * 4);
        }
    }
    for place in [12, 16] {
        let list = at(place) as usize;
        if list != 0 {
            let len = u16::from_le_bytes([bytes[list + 2], bytes[list + 3]]);
            end = end.max(list + usize::from(len));
        }
    }
    end
}

/// The rights that were met, each once.
type Rights = Mutex<HashMap<Vec<u8>, u32>>;

/// How the file at `path` is. The lists of folders say it as well, but an old length for a file with another name.
fn node(path: &Path, known: &Rights) -> io::Result<(u64, Node)> {
    let file = open(path, FILE_READ_ATTRIBUTES | READ_CONTROL)?;
    let times: FILE_BASIC_INFO = ask(&file, FileBasicInfo)?;
    let len: FILE_STANDARD_INFO = ask(&file, FileStandardInfo)?;
    let id: FILE_ID_INFO = ask(&file, FileIdInfo)?;
    let rights = rights(&file)?;
    let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
    let next = known.len() as u32;
    let is_folder = times.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    let [low, ..] = [0, 8].map(|at| {
        let half: [u8; 8] = std::array::from_fn(|index| id.FileId.Identifier[at + index]);
        u64::from_le_bytes(half)
    });
    let node = Node {
        is_folder,
        len: if is_folder { 0 } else { len.EndOfFile as u64 },
        attributes: times.FileAttributes,
        times: Times {
            made: times.CreationTime as u64,
            written: times.LastWriteTime as u64,
            changed: times.ChangeTime as u64,
            read: times.LastAccessTime as u64,
        },
        rights: *known.entry(rights).or_insert(next),
        id: low,
    };
    Ok((low, node))
}

/// The names in the folder at `path`, with their attributes.
fn names(path: &Path) -> io::Result<Vec<(String, u32)>> {
    let folder = open(path, FILE_LIST_DIRECTORY)?;
    let mut room = vec![0u64; 8 << 10];
    let mut all = Vec::new();
    loop {
        let len = room.len() * 8;
        // SAFETY: the handle is open, and there is as much room as said.
        let done = unsafe {
            GetFileInformationByHandleEx(
                folder.as_raw_handle(),
                FileIdBothDirectoryInfo,
                room.as_mut_ptr().cast(),
                len as u32,
            )
        };
        if done == 0 {
            let why = io::Error::last_os_error();
            return match why.raw_os_error() {
                Some(code) if code == ERROR_NO_MORE_FILES as i32 => Ok(all),
                _ => Err(why),
            };
        }
        let mut at = 0;
        loop {
            // SAFETY: Windows put an entry there, whose name is behind it, and each is at a multiple of 8.
            let (next, attributes, name) = unsafe {
                let entry = room
                    .as_ptr()
                    .cast::<u8>()
                    .add(at)
                    .cast::<FILE_ID_BOTH_DIR_INFO>();
                let units = std::slice::from_raw_parts(
                    (&raw const (*entry).FileName).cast::<u16>(),
                    (*entry).FileNameLength as usize / 2,
                );
                let name = String::from_utf16(units);
                ((*entry).NextEntryOffset, (*entry).FileAttributes, name)
            };
            match name {
                Ok(name) if matches!(&*name, "." | "..") => {}
                Ok(name) => all.push((name, attributes)),
                Err(_) => return Err(io::Error::other("a name in it is no text")),
            }
            if next == 0 {
                break;
            }
            at += next as usize;
        }
    }
}

/// A folder that is still to be looked into: which one it is, and where it is below the system's.
struct Waiting {
    which: Which,
    below: PathBuf,
}

/// What a folder has, and what of it was left out.
type Found = (Vec<Seen>, Vec<(PathBuf, String)>);

fn look(system: &Path, below: &Path, known: &Rights) -> Found {
    let (mut seen, mut left_out) = (Vec::new(), Vec::new());
    let all = match names(&system.join(below)) {
        Ok(all) => all,
        Err(why) => {
            left_out.push((below.to_owned(), why.to_string()));
            return (seen, left_out);
        }
    };
    for (name, attributes) in all {
        let path = below.join(&name);
        let small = path.to_string_lossy().to_lowercase();
        if OF_THIS_COMPUTER.contains(&&*small) {
            left_out.push((path, "it is this computer's own".to_owned()));
            continue;
        }
        // A link of any kind, or a file that is not there until somebody reads it.
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            left_out.push((path, "it leads elsewhere".to_owned()));
            continue;
        }
        match node(&system.join(&path), known) {
            Ok((id, node)) => seen.push(Seen { name, id, node }),
            Err(why) => left_out.push((path, why.to_string())),
        }
    }
    (seen, left_out)
}

/// The disk's files: a folder `Windows`, and in it those of `folders` in the folder `system`, with all that is below them.
pub fn list(system: &Path, folders: &[&str]) -> io::Result<Listed> {
    let known = Rights::default();
    let mut tree = Tree::default();
    let (_, top) = node(system, &known)?;
    // The disk's own top folder is as the system's here. A guest's disk is no drive of this computer.
    tree.nodes.extend([top.clone(), top]);
    const SYSTEM: Which = 1;
    tree.names.push(Name {
        folder: TOP,
        of: SYSTEM,
        name: "Windows".to_owned(),
    });
    let mut left_out = Vec::new();
    let mut waiting = Vec::new();
    for folder in folders {
        let (_, node) = node(&system.join(folder), &known)?;
        waiting.push(Waiting {
            which: tree.nodes.len() as Which,
            below: folder.into(),
        });
        tree.names.push(Name {
            folder: SYSTEM,
            of: tree.nodes.len() as Which,
            name: (*folder).to_owned(),
        });
        tree.nodes.push(node);
    }
    let mut files: HashMap<u64, Which> = HashMap::new();
    let processors = std::thread::available_parallelism().map_or(1, |count| count.get());
    while !waiting.is_empty() {
        let next = AtomicUsize::new(0);
        let found: Vec<Mutex<Found>> = waiting.iter().map(|_| Mutex::default()).collect();
        std::thread::scope(|threads| {
            for _ in 0..processors.min(waiting.len()) {
                threads.spawn(|| loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(one) = waiting.get(index) else {
                        break;
                    };
                    let seen = look(system, &one.below, &known);
                    *found[index].lock().unwrap_or_else(PoisonError::into_inner) = seen;
                });
            }
        });
        let mut below = Vec::new();
        for (folder, found) in waiting.iter().zip(found) {
            let (seen, left) = found.into_inner().unwrap_or_else(PoisonError::into_inner);
            left_out.extend(left);
            for one in seen {
                let next = tree.nodes.len() as Which;
                let of = match one.node.is_folder {
                    true => next,
                    // Another name of a file that was seen.
                    false => *files.entry(one.id).or_insert(next),
                };
                if of == next {
                    if one.node.is_folder {
                        below.push(Waiting {
                            which: next,
                            below: folder.below.join(&one.name),
                        });
                    }
                    tree.nodes.push(one.node);
                }
                tree.names.push(Name {
                    folder: folder.which,
                    of,
                    name: one.name,
                });
            }
        }
        waiting = below;
    }
    let known = known.into_inner().unwrap_or_else(PoisonError::into_inner);
    let mut rights: Vec<(Vec<u8>, u32)> = known.into_iter().collect();
    rights.sort_by_key(|(_, number)| *number);
    tree.rights = rights.into_iter().map(|(one, _)| one).collect();
    Ok(Listed { tree, left_out })
}

/// What those files hold. A file that was read once stays open, so that it is the same one until the end, also when this
/// computer's system puts another in its place.
pub struct Held {
    system: PathBuf,
    open: Mutex<HashMap<Which, Arc<File>>>,
}

impl Held {
    /// Those of the folder `system`.
    pub fn new(system: PathBuf) -> Held {
        Held {
            system,
            open: Mutex::default(),
        }
    }

    fn file(&self, table: &Table, file: Which) -> io::Result<Arc<File>> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = open.get(&file) {
            return Ok(known.clone());
        }
        let path = table.path(file);
        let below = path.split_once('\\').map_or("", |(_, below)| below);
        let path = self.system.join(below);
        let failed = |why: io::Error| io::Error::new(why.kind(), format!("{below}: {why}"));
        // Whoever writes to it would change the guest's file.
        let found = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(path)
            .map_err(failed)?;
        if found.metadata().map_err(failed)?.len() != table.node(file).len {
            return Err(io::Error::other(format!(
                "{below} is another one than when the disk was made"
            )));
        }
        let found = Arc::new(found);
        open.insert(file, found.clone());
        Ok(found)
    }
}

impl Contents for Held {
    fn read(&self, table: &Table, file: Which, at: u64, into: &mut [u8]) -> io::Result<()> {
        let file = self.file(table, file)?;
        let mut done = 0;
        while done < into.len() {
            match file.seek_read(&mut into[done..], at + done as u64)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                count => done += count,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn w_fr8_the_files_are_listed_once_and_what_is_this_computers_is_not() {
        let system = std::env::temp_dir().join(format!("dsw-listed-{}", std::process::id()));
        fs::create_dir_all(system.join("System32/config")).unwrap();
        fs::create_dir_all(system.join("WinSxS/part")).unwrap();
        fs::write(system.join("System32/config/SYSTEM"), "of this computer").unwrap();
        fs::write(system.join("WinSxS/part/a.dll"), "library").unwrap();
        fs::hard_link(
            system.join("WinSxS/part/a.dll"),
            system.join("System32/A.dll"),
        )
        .unwrap();
        let listed = list(&system, &["System32", "WinSxS"]).unwrap();
        // The top, the system, its two folders, the part, and the file.
        assert_eq!(listed.tree.nodes.len(), 6);
        let mut names: Vec<_> = listed.tree.names.iter().map(|one| &*one.name).collect();
        names.sort();
        assert_eq!(
            names,
            ["A.dll", "System32", "WinSxS", "Windows", "a.dll", "part"]
        );
        let left: Vec<_> = listed.left_out.iter().map(|(path, _)| path).collect();
        assert_eq!(left, [Path::new(r"System32\config")]);
        let file = listed.tree.nodes.iter().position(|node| node.len == 7);
        let form = dsw_volume::table::Form {
            sectors: 1 << 20,
            before: 0,
            serial: 1,
            name: String::new(),
            letters: (0..=u16::MAX).collect(),
            made: 0,
        };
        let table = Table::new(listed.tree, form).unwrap();
        let mut read = [0; 4];
        let held = Held::new(system.clone());
        held.read(&table, file.unwrap() as Which, 3, &mut read)
            .unwrap();
        assert_eq!(&read, b"rary");
        drop(held);
        fs::remove_dir_all(system).unwrap();
    }
}
