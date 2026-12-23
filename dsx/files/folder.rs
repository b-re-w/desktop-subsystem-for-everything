//! Folders of the host that the guest's kernel shows as a file system of its own.
//!
//! The kernel asks for a file by the folder's name and the path below it, and the host answers
//! with its own file calls: there is no server, no message and no copy kept here. What the
//! signed-in user may not open, the guest may not either.
//!
//! A path never leaves its folder. Each name on it is checked ([`check_name`]), and what was
//! opened is asked where it really is, after every link was followed. It is asked of the open
//! file and not of the path, so nothing can be put in its place in between. A name is made,
//! removed or moved in a folder that was opened and checked so, and only as that one name.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::file_share::ninep::{check_name, errno, errno_of};

#[cfg(windows)]
#[path = "folder.mingw.rs"]
mod host;
#[cfg(target_os = "linux")]
#[path = "folder.linux.rs"]
mod host;
#[cfg(target_os = "macos")]
#[path = "folder.macos.rs"]
mod host;

#[cfg(windows)]
pub use host::beside;

/// Why a call failed: one of Linux's error numbers, which is what the guest is told.
pub type Errno = u32;

/// What a file is.
pub const FILE: u32 = 1;
pub const FOLDER: u32 = 2;

/// What a file is opened to do ([`Folders::open`]): either, or both added up.
pub const READ: u32 = 1;
pub const WRITE: u32 = 2;
/// Added to both: the bytes go between the disk and the caller's memory, past the host's
/// cache, so that they are in memory once. The caller reads and writes whole sectors only,
/// from memory that begins at a multiple of a page.
pub const DIRECT: u32 = 4;

/// The path that stands for every drive the host has, instead of one folder: `/` has a folder
/// for each, and what is below it is the drive's. The drives are asked of the host each time, so
/// one that is plugged in is there at once, and one that is taken out is gone.
pub const EVERY_DRIVE: &str = "*";

/// The place to write at that is the end of the file, wherever that is by then.
pub const END: u64 = u64::MAX;

/// What the host says of a file, laid out as the guest's kernel reads it.
///
/// `id` and `born` together name the file as long as it exists, whatever it is called: the
/// host gives an id again after a file is gone, but not with the same moment it was made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct About {
    pub id: u64,
    /// When the file was made, in nanoseconds since 1970, or 0 on a host that never gives an
    /// id twice.
    pub born: i64,
    /// When the file was read and changed, in nanoseconds since 1970.
    pub read: i64,
    pub changed: i64,
    pub size: u64,
    /// [`FILE`] or [`FOLDER`].
    pub kind: u32,
    /// How many names the file has.
    pub links: u32,
    /// 1 when the host lets nobody write it.
    pub read_only: u32,
    /// 1 when the host finds a file by other spellings of its name too.
    pub folds: u32,
}

/// One name in a folder.
#[derive(Debug, Clone)]
struct Entry {
    id: u64,
    kind: u32,
    name: String,
}

/// How long an entry is before its name, in what [`Folders::list`] writes.
const ENTRY: usize = 16;

struct Shared {
    name: String,
    root: Root,
}

/// What the guest sees at `/` of a folder.
enum Root {
    Folder(Place),
    /// The host's drives ([`EVERY_DRIVE`]).
    Drives,
}

/// The host's calls that find a file by its name: they take the rights of whoever makes them.
trait Calls: Send + Sync {
    fn open(&self, path: &Path, purpose: host::For) -> io::Result<File>;
    fn make(&self, parent: &File, name: &str, folder: bool) -> io::Result<File>;
    fn remove(&self, parent: &File, name: &str, folder: bool) -> io::Result<()>;
    fn rename(
        &self,
        old: &File,
        old_name: &str,
        new: &File,
        new_name: &str,
        replace: bool,
    ) -> io::Result<()>;
    fn is_spelled(&self, path: &Path) -> io::Result<bool>;
    fn space(&self, path: &Path) -> io::Result<(u64, u64)>;
    fn drives(&self) -> Vec<(String, PathBuf)>;
}

/// This process makes the calls itself.
struct Own;

impl Calls for Own {
    fn open(&self, path: &Path, purpose: host::For) -> io::Result<File> {
        host::open(path, purpose)
    }

    fn make(&self, parent: &File, name: &str, folder: bool) -> io::Result<File> {
        host::make(parent, name, folder)
    }

    fn remove(&self, parent: &File, name: &str, folder: bool) -> io::Result<()> {
        host::remove(parent, name, folder)
    }

    fn rename(
        &self,
        old: &File,
        old_name: &str,
        new: &File,
        new_name: &str,
        replace: bool,
    ) -> io::Result<()> {
        host::rename(old, old_name, new, new_name, replace)
    }

    fn is_spelled(&self, path: &Path) -> io::Result<bool> {
        host::is_spelled(path)
    }

    fn space(&self, path: &Path) -> io::Result<(u64, u64)> {
        host::space(path)
    }

    fn drives(&self) -> Vec<(String, PathBuf)> {
        host::drives()
    }
}

/// A folder of the host that paths begin at and never leave.
#[derive(Clone)]
struct Place {
    path: PathBuf,
    /// Who makes the calls for its files.
    calls: Arc<dyn Calls>,
    /// Where the host says the folder is, as it says it of an open file.
    real: PathBuf,
    /// Tells the ids of one drive's files from another's: each drive counts its own.
    drive: u64,
}

impl Place {
    fn new(path: PathBuf, drive: u64, calls: Arc<dyn Calls>) -> io::Result<Place> {
        let file = calls.open(&path, host::For::Looking)?;
        Ok(Place {
            calls,
            real: host::real_path(&file)?,
            path,
            drive,
        })
    }

    fn about(&self, file: &File) -> io::Result<About> {
        let mut about = host::about(file)?;
        about.id ^= self.drive;
        Ok(about)
    }
}

/// A file or folder of the host by its path.
struct Below {
    place: Place,
    path: PathBuf,
}

/// The folder that has the drives, which is no folder of the host's.
const DRIVES: About = About {
    id: 1,
    born: 0,
    read: 0,
    changed: 0,
    size: 0,
    kind: FOLDER,
    links: 1,
    read_only: 1,
    folds: host::FOLDS,
};

/// A number for the drive called `name` that no other drive is likely to have (FNV-1a).
fn drive_number(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |number, byte| {
        (number ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

struct Open {
    /// `None` for the folder that has the drives.
    file: Option<File>,
    folder: usize,
    below: Option<Below>,
    /// The file was opened to go past the host's cache.
    direct: bool,
    /// The file's id, when it was opened to be written.
    written: Option<u64>,
    /// The guest set the file's times, and nothing was written since.
    timed: AtomicBool,
    /// The host was told that the file may have holes.
    holes: AtomicBool,
    /// A folder's names as they were when the reading of them began.
    entries: Mutex<Vec<Entry>>,
}

/// The folders one kernel has, and the files it has open in them.
pub struct Folders {
    shared: Vec<Shared>,
    open: Mutex<HashMap<u64, Arc<Open>>>,
    next: AtomicU64,
}

impl Open {
    fn file(&self) -> Result<&File, Errno> {
        self.file.as_ref().ok_or(errno::EINVAL)
    }
}

impl Folders {
    /// `folders` are what the guest calls each folder, and where it is on the host, or
    /// [`EVERY_DRIVE`].
    pub fn new(folders: &[(String, PathBuf)]) -> io::Result<Self> {
        let shared = folders
            .iter()
            .map(|(name, path)| {
                let root = if path.as_os_str() == EVERY_DRIVE {
                    Root::Drives
                } else {
                    Root::Folder(Place::new(std::path::absolute(path)?, 0, Arc::new(Own))?)
                };
                Ok(Shared {
                    name: name.clone(),
                    root,
                })
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            shared,
            open: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        })
    }

    /// The number of the folder `name`.
    pub fn find(&self, name: &str) -> Result<usize, Errno> {
        self.shared
            .iter()
            .position(|shared| shared.name == name)
            .ok_or(errno::ENOENT)
    }

    /// What the host says of the file at `path` in folder `folder`. A path is the names from
    /// the folder, each after a `/`; the folder itself is `/`.
    pub fn look(&self, folder: usize, path: &[u8]) -> Result<About, Errno> {
        match self.below(folder, path)? {
            Some(below) => at(&below, host::For::Looking).map(|(_, about)| about),
            None => Ok(DRIVES),
        }
    }

    /// Whether the last name of `path` is spelled the way the host keeps it. A host that does
    /// not tell large letters from small ones finds a file by other spellings too.
    pub fn is_spelled(&self, folder: usize, path: &[u8]) -> Result<bool, Errno> {
        match self.below(folder, path)? {
            // A drive's name is found by one spelling alone.
            Some(below) if below.path != below.place.path => {
                below.place.calls.is_spelled(&below.path).map_err(number_of)
            }
            _ => Ok(true),
        }
    }

    /// Opens the file or folder at `path` in `folder`, for [`READ`], [`WRITE`] or both, and
    /// [`DIRECT`] with both. The number stands for it until [`Folders::close`].
    pub fn open(&self, folder: usize, path: &[u8], how: u32) -> Result<(u64, About), Errno> {
        let below = self.below(folder, path)?;
        let purpose = match (how & READ != 0, how & WRITE != 0, how & DIRECT != 0) {
            (true, true, true) => host::For::Direct,
            (_, _, true) => return Err(errno::EINVAL),
            (true, false, false) => host::For::Reading,
            (false, true, false) => host::For::Writing,
            (true, true, false) => host::For::Both,
            (false, false, false) => host::For::Looking,
        };
        let (file, about) = match &below {
            Some(below) => {
                let (file, about) = at(below, purpose)?;
                (Some(file), about)
            }
            None if how & WRITE != 0 => return Err(errno::EISDIR),
            None => (None, DRIVES),
        };
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let open = Open {
            file,
            folder,
            below,
            direct: matches!(purpose, host::For::Direct),
            written: (how & WRITE != 0).then_some(about.id),
            timed: AtomicBool::new(false),
            holes: AtomicBool::new(false),
            entries: Mutex::new(Vec::new()),
        };
        self.files().insert(number, Arc::new(open));
        Ok((number, about))
    }

    pub fn close(&self, open: u64) {
        let gone = self.files().remove(&open);
        // The host closes the file here, after the lock.
        drop(gone);
    }

    /// What the host says of an open file, also after its name is gone.
    pub fn about(&self, open: u64) -> Result<About, Errno> {
        let open = self.known(open)?;
        match (&open.below, &open.file) {
            (Some(below), Some(file)) => below.place.about(file).map_err(number_of),
            _ => Ok(DRIVES),
        }
    }

    /// Reads from byte `at` of an open file, until `into` is full or the file ends.
    pub fn read(&self, open: u64, at: u64, into: &mut [u8]) -> Result<usize, Errno> {
        let open = self.known(open)?;
        if open.direct && host::refuses_direct(at, into.len()) {
            return Err(errno::EINVAL);
        }
        let mut done = 0;
        while done < into.len() {
            match host::read_at(open.file()?, at + done as u64, &mut into[done..]) {
                Ok(0) => break,
                Ok(read) => done += read,
                Err(why) if why.kind() == io::ErrorKind::Interrupted => {}
                // What was read already is the guest's; it meets the error when it goes on.
                Err(_) if done > 0 => break,
                Err(why) => return Err(number_of(why)),
            }
        }
        Ok(done)
    }

    /// Writes `bytes` to an open file from byte `at` on, or after its last byte ([`END`]), and
    /// returns how many were written: fewer when the disk was full after some.
    pub fn write(&self, open: u64, at: u64, bytes: &[u8]) -> Result<usize, Errno> {
        let open = self.known(open)?;
        if open.direct && host::refuses_direct(at, bytes.len()) {
            return Err(errno::EINVAL);
        }
        if open.timed.swap(false, Ordering::Relaxed) {
            host::time_again(open.file()?).map_err(number_of)?;
        }
        let mut done = 0;
        while done < bytes.len() {
            let at = if at == END { END } else { at + done as u64 };
            match host::write_at(open.file()?, at, &bytes[done..]) {
                Ok(0) => break,
                Ok(written) => done += written,
                Err(why) if why.kind() == io::ErrorKind::Interrupted => {}
                Err(_) if done > 0 => break,
                Err(why) => return Err(number_of(why)),
            }
        }
        Ok(done)
    }

    /// The host's own open file behind `open`, for what is done with it as memory.
    pub fn with_file<T>(
        &self,
        open: u64,
        call: impl FnOnce(&File) -> io::Result<T>,
    ) -> Result<T, Errno> {
        call(self.known(open)?.file()?).map_err(number_of)
    }

    /// Makes an open file `size` bytes long.
    pub fn resize(&self, open: u64, size: u64) -> Result<(), Errno> {
        self.known(open)?.file()?.set_len(size).map_err(number_of)
    }

    /// Returns when what was written to an open file, or the names in an open folder, are on
    /// the disk.
    pub fn sync(&self, open: u64) -> Result<(), Errno> {
        match &self.known(open)?.file {
            Some(file) => host::sync(file).map_err(number_of),
            None => Ok(()),
        }
    }

    /// Makes an empty file or a folder (`kind`) at `path`, where nothing may be yet.
    pub fn make(&self, folder: usize, path: &[u8], kind: u32) -> Result<About, Errno> {
        let (parent, name) = self.parent(folder, path)?;
        let file = parent
            .place
            .calls
            .make(&parent.file, name, kind == FOLDER)
            .map_err(number_of)?;
        parent.place.about(&file).map_err(number_of)
    }

    /// Takes the name at `path` away, which is a file's or an empty folder's (`kind`). Whoever
    /// has the file open keeps it.
    pub fn remove(&self, folder: usize, path: &[u8], kind: u32) -> Result<(), Errno> {
        let (parent, name) = self.parent(folder, path)?;
        parent
            .place
            .calls
            .remove(&parent.file, name, kind == FOLDER)
            .map_err(number_of)
    }

    /// Gives what is at `from` the name `to`. What had that name before is gone then, unless
    /// `replace` is false: then the call fails.
    pub fn rename(
        &self,
        folder: usize,
        from: &[u8],
        to: &[u8],
        replace: bool,
    ) -> Result<(), Errno> {
        let (old, old_name) = self.parent(folder, from)?;
        let (new, new_name) = self.parent(folder, to)?;
        old.place
            .calls
            .rename(&old.file, old_name, &new.file, new_name, replace)
            .map_err(number_of)
    }

    /// Keeps room on the disk for the `length` bytes from `at` on, and makes the file that long
    /// if it is shorter. The file is as long as before when there is not that much room.
    pub fn reserve(&self, open: u64, at: u64, length: u64) -> Result<(), Errno> {
        host::reserve(self.known(open)?.file()?, at, length).map_err(number_of)
    }

    /// Makes the `length` bytes from `at` on zeros and gives the host the room on its disk back.
    /// The file is as long as before. How much comes back at a time is the host's to say: what
    /// is left of it at either end is written over.
    pub fn clear(&self, open: u64, at: u64, length: u64) -> Result<(), Errno> {
        let open = self.known(open)?;
        host::clear(open.file()?, &open.holes, at, length).map_err(number_of)
    }

    /// Sets when the file `id` was last read and changed, each if given. `path` is where it is,
    /// or was: another file may have that name by now, and a file without a name is found when
    /// it is open to be written.
    pub fn set_times(
        &self,
        folder: usize,
        path: &[u8],
        id: u64,
        read: Option<i64>,
        changed: Option<i64>,
    ) -> Result<(), Errno> {
        let named = self.named(folder, path, id);
        let writers = self.writers(folder, id);
        match named {
            Ok(file) => host::set_times(&file, read, changed).map_err(number_of)?,
            Err(why) if writers.is_empty() => return Err(why),
            Err(_) => {}
        }
        // A host may note the last write only when the file it was made through is closed, and
        // would put that over the time set here unless it was set through the same one.
        for open in writers {
            host::set_times(open.file()?, read, changed).map_err(number_of)?;
            open.timed.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Has the host let nobody write the file `id`, or let its owner again. `path` is as for
    /// [`Folders::set_times`].
    pub fn set_read_only(
        &self,
        folder: usize,
        path: &[u8],
        id: u64,
        on: bool,
    ) -> Result<(), Errno> {
        match self.named(folder, path, id) {
            Ok(file) => host::set_read_only(&file, on).map_err(number_of),
            Err(why) => {
                let writers = self.writers(folder, id);
                let open = writers.first().ok_or(why)?;
                host::set_read_only(open.file()?, on).map_err(number_of)
            }
        }
    }

    /// The file at `path`, open to be changed, when it is the one with `id`.
    fn named(&self, folder: usize, path: &[u8], id: u64) -> Result<File, Errno> {
        let below = self.below(folder, path)?.ok_or(errno::EACCES)?;
        let (file, about) = at(&below, host::For::Changing)?;
        if about.id != id {
            return Err(errno::ENOENT);
        }
        Ok(file)
    }

    /// Where the file `id` is open to be written.
    fn writers(&self, folder: usize, id: u64) -> Vec<Arc<Open>> {
        self.files()
            .values()
            .filter(|open| open.folder == folder && open.written == Some(id))
            .cloned()
            .collect()
    }

    /// Writes the names of an open folder from number `from` on into `into`, as many as fit,
    /// and returns how many bytes they took: 0 after the last. Each is its id (8 bytes), its
    /// kind and the length of its name (4 bytes each), and the name, and begins at a multiple
    /// of 8. Names are read from the host when `from` is 0.
    ///
    /// Left out is what the guest could not open: a name that is not one, what leads out of
    /// the folder, and what is neither a file nor a folder.
    pub fn list(&self, open: u64, from: u64, into: &mut [u8]) -> Result<usize, Errno> {
        let open = self.known(open)?;
        let mut entries = open.entries.lock().unwrap_or_else(|held| held.into_inner());
        if from == 0 {
            *entries = match (&open.below, &open.file) {
                (Some(below), Some(file)) => host::names(file, &below.path)
                    .map_err(number_of)?
                    .into_iter()
                    .filter_map(|found| entry(below, found))
                    .collect(),
                _ => drives()
                    .into_iter()
                    .filter_map(|(name, place)| {
                        let below = Below {
                            path: place.path.clone(),
                            place,
                        };
                        let (_, about) = at(&below, host::For::Looking).ok()?;
                        Some(Entry {
                            id: about.id,
                            kind: about.kind,
                            name,
                        })
                    })
                    .collect(),
            };
        }
        let mut done = 0;
        for entry in entries.iter().skip(from as usize) {
            let end = done + ENTRY + entry.name.len();
            let next = end.next_multiple_of(8);
            if next > into.len() {
                if done == 0 {
                    return Err(errno::EINVAL);
                }
                break;
            }
            into[done..done + 8].copy_from_slice(&entry.id.to_ne_bytes());
            into[done + 8..done + 12].copy_from_slice(&entry.kind.to_ne_bytes());
            into[done + 12..done + 16].copy_from_slice(&(entry.name.len() as u32).to_ne_bytes());
            into[done + ENTRY..end].copy_from_slice(entry.name.as_bytes());
            into[end..next].fill(0);
            done = next;
        }
        Ok(done)
    }

    /// The size of the disk that `path` of folder `folder` is on, and what is free of it for the
    /// user. The folder that has the drives is on none.
    pub fn space(&self, folder: usize, path: &[u8]) -> Result<(u64, u64), Errno> {
        match self.below(folder, path)? {
            Some(below) => below
                .place
                .calls
                .space(&below.place.path)
                .map_err(number_of),
            None => Ok((0, 0)),
        }
    }

    /// Where `path` of `folder` is on the host. `None` for the folder that has the drives.
    fn below(&self, folder: usize, path: &[u8]) -> Result<Option<Below>, Errno> {
        let shared = self.shared.get(folder).ok_or(errno::ENOENT)?;
        let path = std::str::from_utf8(path).map_err(|_| errno::ENOENT)?;
        let mut names = path.split('/').filter(|name| !name.is_empty());
        let place = match &shared.root {
            Root::Folder(place) => place.clone(),
            Root::Drives => {
                let Some(drive) = names.next() else {
                    return Ok(None);
                };
                let path = host::drive(drive).ok_or(errno::ENOENT)?;
                // A drive with no disk in it is not there.
                Place::new(path, drive_number(drive), host::drives_calls())
                    .map_err(|_| errno::ENOENT)?
            }
        };
        let mut whole = place.path.clone();
        for name in names {
            // The host has no file of a name it does not take.
            check_name(name).map_err(|why| match why {
                errno::ENAMETOOLONG => why,
                _ => errno::ENOENT,
            })?;
            whole.push(name);
        }
        Ok(Some(Below { place, path: whole }))
    }

    /// The folder that the last name of `path` is in, open and checked, and that name.
    fn parent<'a>(&self, folder: usize, path: &'a [u8]) -> Result<(Parent, &'a str), Errno> {
        let path = std::str::from_utf8(path).map_err(|_| errno::EINVAL)?;
        let (parent, name) = path.rsplit_once('/').ok_or(errno::EINVAL)?;
        check_name(name)?;
        // The host's drives are not the guest's to make or to name.
        let below = self
            .below(folder, parent.as_bytes())?
            .ok_or(errno::EACCES)?;
        let (file, about) = at(&below, host::For::Looking)?;
        if about.kind != FOLDER {
            return Err(errno::ENOTDIR);
        }
        let place = below.place;
        Ok((Parent { file, place }, name))
    }

    fn known(&self, open: u64) -> Result<Arc<Open>, Errno> {
        self.files().get(&open).cloned().ok_or(errno::EBADF)
    }

    fn files(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Arc<Open>>> {
        self.open.lock().unwrap_or_else(|held| held.into_inner())
    }
}

/// An open folder in which a name is made, removed or moved.
struct Parent {
    file: File,
    place: Place,
}

fn at(below: &Below, purpose: host::For) -> Result<(File, About), Errno> {
    let file = below
        .place
        .calls
        .open(&below.path, purpose)
        .map_err(number_of)?;
    let real = host::real_path(&file).map_err(number_of)?;
    if !host::is_below(&real, &below.place.real) {
        return Err(errno::EACCES);
    }
    let about = below.place.about(&file).map_err(number_of)?;
    Ok((file, about))
}

fn entry(folder: &Below, found: host::Found) -> Option<Entry> {
    let name = found.name.to_str()?;
    check_name(name).ok()?;
    let (id, kind) = match found.is {
        Some((id, kind)) => (id ^ folder.place.drive, kind),
        // A link: what matters is where it leads.
        None => {
            let below = Below {
                place: folder.place.clone(),
                path: folder.path.join(name),
            };
            let (_, about) = at(&below, host::For::Looking).ok()?;
            (about.id, about.kind)
        }
    };
    Some(Entry {
        id,
        kind,
        name: name.to_owned(),
    })
}

/// Where each drive of the host is that the guest sees at `/` of [`EVERY_DRIVE`] now, by the name
/// it has there.
pub fn every_drive() -> Vec<(String, PathBuf)> {
    host::drives()
}

/// The drives the host has now, by name. One with no disk in it is left out.
fn drives() -> Vec<(String, Place)> {
    let calls = host::drives_calls();
    calls
        .drives()
        .into_iter()
        .filter_map(|(name, path)| {
            let place = Place::new(path, drive_number(&name), Arc::clone(&calls)).ok()?;
            Some((name, place))
        })
        .collect()
}

/// The folders a container has to be let into for the drives, those the host has now. None when
/// the calls are made outside it.
pub fn drives_kept_in() -> Vec<PathBuf> {
    host::drives_kept_in()
}

fn number_of(why: io::Error) -> Errno {
    host::number_of(&why).unwrap_or_else(|| errno_of(why))
}
