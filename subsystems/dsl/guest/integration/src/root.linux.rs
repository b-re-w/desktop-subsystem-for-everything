//! A distribution's files, below the folder its disk is mounted at or as its own programs see
//! them. A link leads where it would inside the distribution and never out of it.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::tree::{Kind, Tree};

pub struct Root(File);

impl Root {
    pub fn open(folder: &Path) -> io::Result<Root> {
        File::open(folder).map(Root)
    }

    /// Opens `path` of the distribution.
    pub fn at(&self, path: &str, flags: libc::c_int) -> io::Result<File> {
        let path = CString::new(path)?;
        // SAFETY: plain data that the kernel reads, for which zero is a value.
        let mut how: libc::open_how = unsafe { std::mem::zeroed() };
        // A pipe in the place of a file would hold the caller up without O_NONBLOCK. One that is
        // only looked at is not opened, and openat2 takes neither flag with O_PATH.
        let opened = match flags & libc::O_PATH {
            0 => libc::O_NONBLOCK | libc::O_NOCTTY,
            _ => 0,
        };
        how.flags = (flags | libc::O_CLOEXEC | opened) as u64;
        how.resolve = libc::RESOLVE_IN_ROOT;
        // SAFETY: a NUL-terminated path and a structure of the given size.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                self.0.as_raw_fd(),
                path.as_ptr(),
                &how,
                std::mem::size_of::<libc::open_how>(),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the kernel just made the descriptor for this caller alone.
        Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd as i32) }))
    }

    fn kind(&self, path: &str) -> Option<Kind> {
        let kind = self.at(path, libc::O_PATH).ok()?.metadata().ok()?;
        match kind.file_type() {
            kind if kind.is_dir() => Some(Kind::Folder),
            kind if kind.is_file() => Some(Kind::File),
            _ => None,
        }
    }
}

/// The path that names an open file, whatever its own is by now.
pub fn path_of(file: &File) -> String {
    format!("/proc/self/fd/{}", file.as_raw_fd())
}

impl Tree for Root {
    fn read(&self, path: &str, most: usize) -> Option<Vec<u8>> {
        let file = self.at(path, libc::O_RDONLY).ok()?;
        let about = file.metadata().ok()?;
        if !about.is_file() || about.len() > most as u64 {
            return None;
        }
        let mut bytes = Vec::with_capacity(about.len() as usize);
        // The file may have grown since.
        file.take(most as u64 + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() <= most).then_some(bytes)
    }

    fn list(&self, path: &str) -> Vec<(String, Kind)> {
        let Ok(folder) = self.at(path, libc::O_RDONLY | libc::O_DIRECTORY) else {
            return Vec::new();
        };
        let Ok(names) = std::fs::read_dir(path_of(&folder)) else {
            return Vec::new();
        };
        names
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let kind = entry.file_type().ok()?;
                let kind = if kind.is_dir() {
                    Kind::Folder
                } else if kind.is_file() {
                    Kind::File
                } else if kind.is_symlink() {
                    self.kind(&format!("{path}/{name}"))?
                } else {
                    return None;
                };
                Some((name, kind))
            })
            .collect()
    }

    fn runs(&self, path: &str) -> bool {
        self.at(path, libc::O_PATH)
            .and_then(|file| file.metadata())
            .is_ok_and(|about| about.is_file() && about.mode() & 0o111 != 0)
    }

    fn behind(&self, path: &str) -> Option<String> {
        let own = |file: &File| {
            let path = std::fs::read_link(path_of(file)).ok()?;
            path.into_os_string().into_string().ok()
        };
        let (root, file) = (own(&self.0)?, own(&self.at(path, libc::O_PATH).ok()?)?);
        let below = file.strip_prefix(root.trim_end_matches('/'))?;
        below.starts_with('/').then(|| below.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn lfr5_a_link_leads_inside_the_distribution() {
        let folder = std::env::temp_dir().join(format!("dsl-root-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("usr/share")).unwrap();
        std::fs::write(folder.join("usr/share/a"), "inside").unwrap();
        // Absolute, and up past the top: both stay in the distribution.
        symlink("/usr/share/a", folder.join("absolute")).unwrap();
        symlink("../../../usr/share", folder.join("up")).unwrap();
        let root = Root::open(&folder).unwrap();
        assert_eq!(root.read("/absolute", 100).unwrap(), b"inside");
        assert_eq!(root.read("/up/a", 100).unwrap(), b"inside");
        assert_eq!(root.read("/absolute", 3), None);
        assert_eq!(root.read("/usr", 100), None);
        for path in ["/absolute", "/up/a", "/usr/share/a"] {
            assert_eq!(root.behind(path).as_deref(), Some("/usr/share/a"));
        }
        assert_eq!(root.behind("/none"), None);
        let mut names = root.list("/");
        names.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            names,
            [
                ("absolute".to_owned(), Kind::File),
                ("up".to_owned(), Kind::Folder),
                ("usr".to_owned(), Kind::Folder)
            ]
        );
        assert!(!root.runs("/absolute"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
