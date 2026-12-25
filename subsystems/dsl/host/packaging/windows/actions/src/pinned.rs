//! A folder in a user's profile that the system removes files from.
//!
//! The user may put a link in the place of any folder of theirs, and the system would follow it
//! to files the user may not touch. So each folder of the way is opened as itself, one that is a
//! link is refused, and all stay open: Windows then lets nobody move or replace one.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub struct Pinned {
    path: PathBuf,
    /// Each folder of the way, open.
    _way: Vec<File>,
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
                Err(why) => return Err(Error::new(why.kind(), format!("{path:?}: {why}"))),
            }
            match names.next() {
                Some(name) => path.push(name),
                None => return Ok(Some(Pinned { path, _way: way })),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The names of what is in the folder.
    pub fn names(&self) -> Result<Vec<String>> {
        std::fs::read_dir(&self.path)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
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
        self._way.pop();
        let _ = std::fs::remove_dir(&self.path);
    }
}

/// The attribute of a folder (`FILE_ATTRIBUTE_DIRECTORY`).
const FOLDER: u32 = 0x10;

/// The folder `path`, open as itself.
fn folder(path: &Path) -> Result<File> {
    let open = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        // Not to be removed or moved by others meanwhile.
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
