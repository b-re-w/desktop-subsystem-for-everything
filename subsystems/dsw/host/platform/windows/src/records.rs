//! What is written down of each app of the guest, for the user who installed it.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use dsw_host_core::app::Id;
use dsw_host_core::paths::same;
use dsx_base::user_folders::{own_folder, UserFolder};
use windows_sys::core::GUID;
use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Windows,
    SHGetKnownFolderPath,
};

use crate::wide;

/// A folder of the host's.
fn known(folder: &GUID) -> Result<String, String> {
    let mut path = null_mut();
    // SAFETY: what is returned is freed whatever the answer is, as the host asks.
    unsafe {
        let found = SHGetKnownFolderPath(folder, 0, null_mut(), &mut path);
        let text = (found >= 0).then(|| {
            let length = (0..).take_while(|at| *path.add(*at) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast());
        text.ok_or_else(|| {
            let why = std::io::Error::from_raw_os_error(found);
            format!("finding a folder of the system: {why}")
        })
    }
}

/// The folders of the host's system, of its programs, and of what those keep.
pub fn system_folders() -> Result<Vec<String>, String> {
    let system = [
        FOLDERID_Windows,
        FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesX86,
        FOLDERID_ProgramData,
    ];
    let users = [UserFolder::LocalAppData, UserFolder::RoamingAppData];
    let users = users.map(|folder| Ok(own_folder(folder)?.to_string_lossy().into_owned()));
    (system.iter().map(known)).chain(users).collect()
}

fn has_ending(path: &Path, ending: &str) -> bool {
    path.extension()
        .is_some_and(|found| same(&found.to_string_lossy(), ending))
}

fn remove_folder(folder: &Path) -> Result<(), String> {
    match fs::remove_dir_all(folder) {
        Err(why) if why.kind() != ErrorKind::NotFound => {
            Err(format!("removing {}: {why}", folder.display()))
        }
        _ => Ok(()),
    }
}

/// What is written down of each app: a file for each, and beside it a folder with its pictures.
pub struct Records(pub PathBuf);

impl Records {
    fn path(&self, id: &Id) -> PathBuf {
        self.0.join(format!("{id}.json"))
    }

    /// The folder of what is kept of the app beside its record.
    pub fn folder(&self, id: &Id) -> PathBuf {
        self.0.join(id.as_str())
    }

    /// Where the picture of the app's program `number` is, if it has one.
    pub fn picture(&self, id: &Id, number: usize) -> PathBuf {
        self.folder(id).join(format!("{number}.ico"))
    }

    /// Keeps these pictures of the app's programs, and none else.
    pub fn keep_pictures(&self, id: &Id, pictures: &[Option<Vec<u8>>]) -> Result<(), String> {
        let folder = self.folder(id);
        remove_folder(&folder)?;
        if pictures.iter().all(Option::is_none) {
            return Ok(());
        }
        let failed = |why| format!("writing the pictures in {}: {why}", folder.display());
        fs::create_dir_all(&folder).map_err(failed)?;
        for (number, picture) in pictures.iter().enumerate() {
            if let Some(picture) = picture {
                fs::write(self.picture(id, number), picture).map_err(failed)?;
            }
        }
        Ok(())
    }

    pub fn all(&self) -> Result<Vec<String>, String> {
        let entries = match fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(why) => return Err(format!("reading {}: {why}", self.0.display())),
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| has_ending(path, "json"))
            .map(|path| {
                fs::read_to_string(&path)
                    .map_err(|why| format!("reading {}: {why}", path.display()))
            })
            .collect()
    }

    pub fn read(&self, id: &Id) -> Result<Option<String>, String> {
        let path = self.path(id);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
            Err(why) => Err(format!("reading {}: {why}", path.display())),
        }
    }

    pub fn claim(&self, id: &Id, text: &str) -> Result<bool, String> {
        fs::create_dir_all(&self.0).map_err(|why| format!("making {}: {why}", self.0.display()))?;
        let path = self.path(id);
        let failed = |why| format!("writing {}: {why}", path.display());
        match fs::File::create_new(&path) {
            Ok(mut file) => file.write_all(text.as_bytes()).map_err(|why| {
                let _ = fs::remove_file(&path);
                failed(why)
            })?,
            Err(why) if why.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(why) => return Err(failed(why)),
        }
        Ok(true)
    }

    /// Written beside it first, so that no half of it is ever read. An app that was removed in the
    /// meantime stays so.
    pub fn keep(&self, id: &Id, text: &str) -> Result<(), String> {
        let path = self.path(id);
        let fresh = path.with_extension("new");
        fs::write(&fresh, text)
            .and_then(|()| {
                let [path, fresh] = [&path, &fresh].map(|path| wide(&path.to_string_lossy()));
                // SAFETY: both paths end with a zero.
                let done = unsafe {
                    ReplaceFileW(path.as_ptr(), fresh.as_ptr(), null(), 0, null(), null())
                };
                if done == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            })
            .map_err(|why| {
                let _ = fs::remove_file(&fresh);
                format!("writing {}: {why}", path.display())
            })
    }

    /// Forgets the app, and removes the folder when it was the last.
    pub fn forget(&self, id: &Id) -> Result<(), String> {
        remove_folder(&self.folder(id))?;
        let path = self.path(id);
        match fs::remove_file(&path) {
            Err(why) if why.kind() != ErrorKind::NotFound => {
                return Err(format!("removing {}: {why}", path.display()));
            }
            _ => {}
        }
        // The host removes no folder that has something in it.
        for folder in self.0.ancestors().take(2) {
            if fs::remove_dir(folder).is_err() {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr34_nothing_of_an_app_is_left_where_it_was_written_down() {
        let name = format!("dsw-records-{}", std::process::id());
        let top = std::env::temp_dir().join(name);
        let records = Records(top.join("DSW").join("apps"));
        let [one, two] = ["one", "two"].map(|name| Id::new(name).unwrap());
        assert_eq!(records.all().unwrap(), Vec::<String>::new());
        assert!(records.claim(&one, "first").unwrap());
        assert!(!records.claim(&one, "again").unwrap());
        records.keep(&one, "changed").unwrap();
        // One that was removed meanwhile stays so.
        assert!(records.keep(&two, "late").is_err());
        assert_eq!(records.all().unwrap(), ["changed"]);

        let picture = Some(vec![1, 2, 3]);
        (records.keep_pictures(&one, &[None, picture.clone()])).unwrap();
        assert!(!records.picture(&one, 0).exists());
        assert_eq!(fs::read(records.picture(&one, 1)).ok(), picture);
        records.keep_pictures(&one, &[picture]).unwrap();
        assert!(records.picture(&one, 0).exists() && !records.picture(&one, 1).exists());

        records.forget(&one).unwrap();
        assert_eq!(records.read(&one).unwrap(), None);
        assert!(!top.join("DSW").exists());
        fs::remove_dir(top).unwrap();
    }

    #[test]
    fn x_fr34_the_folders_with_the_hosts_programs_are_known() {
        let folders = system_folders().unwrap();
        assert_eq!(folders.len(), 6);
        assert!(folders.iter().all(|folder| Path::new(folder).is_dir()));
    }
}
