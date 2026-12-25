//! A folder in a user's profile that the system removes files from.
//!
//! The user may put a link in the place of any folder of theirs, and the system would follow it
//! to files the user may not touch. So each folder of the way is opened as itself, one that is a
//! link is refused, and all stay open: Windows then lets nobody move or replace one. An empty
//! folder can also be made a link where it is, so the last one holds a file meanwhile; the others
//! hold the next folder.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::{
    GetFinalPathNameByHandleW, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
    FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, VOLUME_NAME_NT,
};

/// The file that keeps a folder from being empty while it is held.
const KEEPER: &str = "dsl-setup.hold";

pub struct Pinned {
    path: PathBuf,
    /// Each folder of the way, open.
    way: Vec<File>,
    /// Keeps the last of them from being empty.
    keeper: File,
}

impl Pinned {
    /// The folder `below` in `root`, which nobody but the system may replace; `None` when it is
    /// not there.
    pub fn open(root: &Path, below: &Path) -> Result<Option<Pinned>> {
        let mut path = root.to_owned();
        let mut way = Vec::new();
        let mut names = below.iter();
        loop {
            match folder(&path) {
                Ok(open) => way.push(open),
                Err(why) if why.kind() == ErrorKind::NotFound => return Ok(None),
                Err(why) => return Err(told(&path, why)),
            }
            match names.next() {
                Some(name) => path.push(name),
                None => break,
            }
        }
        let keeper = keep(&way[way.len() - 1], &path).map_err(|why| told(&path, why))?;
        Ok(Some(Pinned { path, way, keeper }))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The names of what is in the folder.
    pub fn names(&self) -> Result<Vec<String>> {
        std::fs::read_dir(&self.path)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .filter(|name| !name.as_ref().is_ok_and(|name| name == KEEPER))
            .collect()
    }

    /// Removes `name` in the folder with all that is in it. Of a link, the link itself goes and
    /// what it leads to stays, also of one deeper below.
    pub fn remove(&self, name: &str) -> Result<()> {
        // A name is one step: nothing in it leads out of the folder.
        if name.is_empty() || name == "." || name == ".." || name.contains(['\\', '/', ':']) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let path = self.path.join(name);
        let known = match std::fs::symlink_metadata(&path) {
            Ok(known) => known,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(()),
            Err(why) => return Err(why),
        };
        let link = known.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        let folder = known.file_attributes() & FOLDER != 0;
        match (folder, link) {
            (true, true) => std::fs::remove_dir(&path),
            // It opens each folder below as itself too, and goes on from the open one.
            (true, false) => std::fs::remove_dir_all(&path),
            (false, _) => std::fs::remove_file(&path),
        }
        .map_err(|why| Error::new(why.kind(), format!("{}: {why}", path.display())))
    }

    /// Removes the folder itself when nothing is left in it.
    pub fn remove_if_empty(mut self) {
        drop(self.keeper);
        self.way.pop();
        // The folder it is in may be empty without it, so that one gets a file for this moment.
        if let (Some(open), Some(path)) = (self.way.last(), self.path.parent()) {
            if let Ok(_keeper) = keep(open, path) {
                let _ = std::fs::remove_dir(&self.path);
            }
        }
    }
}

/// The attribute of a folder (`FILE_ATTRIBUTE_DIRECTORY`).
const FOLDER: u32 = 0x10;

/// The folder `path`, open as itself.
fn folder(path: &Path) -> Result<File> {
    let open = OpenOptions::new()
        // Not to be removed or moved by others meanwhile. Windows holds others to that only for
        // one who also reads the folder: to have its attributes alone does not count.
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let kind = open.metadata()?.file_attributes();
    if kind & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Error::other("a link is in the folder's place"));
    }
    if kind & FOLDER == 0 {
        return Err(ErrorKind::NotADirectory.into());
    }
    Ok(open)
}

fn told(path: &Path, why: Error) -> Error {
    Error::new(why.kind(), format!("{}: {why}", path.display()))
}

/// Puts a file in the folder `open`, which is at `path`. Nobody else can remove it, and it goes
/// when it is closed.
fn keep(open: &File, path: &Path) -> Result<File> {
    let keeper = OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path.join(KEEPER))?;
    // The folder may have been a link until now, and the file be somewhere else.
    if place(&keeper)?.parent() != Some(place(open)?.as_path()) {
        return Err(Error::other("a link was in the folder's place"));
    }
    Ok(keeper)
}

/// Where an open file or folder really is.
fn place(open: &File) -> Result<PathBuf> {
    let mut path = vec![0u16; 32 << 10];
    // SAFETY: an open handle, and room of the length given.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            open.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_NT,
        )
    } as usize;
    if length == 0 {
        return Err(Error::last_os_error());
    }
    let path = path.get(..length).ok_or(ErrorKind::InvalidData)?;
    Ok(OsString::from_wide(path).into())
}
