//! Which of the host's folders and drives each distribution sees.
//!
//! The definitions are the same for every distribution, and the values are each one's own: they
//! are kept in the distribution's folder of the state and go with it. What was not chosen has
//! the default, which is on, except in a sandbox: there nothing of the host is seen until the
//! user turns it on.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use dsl_integration_protocol::shares::{Place, Seen, DRIVES, FOLDER};
use dsx_files::file_share::{ShareHost, FOLDERS};
use dsx_files::folder::EVERY_DRIVE;

use crate::layout;
use crate::number::number;
use crate::parts::Given;

/// The word the drives are chosen by.
pub const ALL_DRIVES: &str = "drives";

/// What each distribution sees, by its id.
pub type AllShares = BTreeMap<String, Shares>;

/// What the user chose for one distribution.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chosen {
    /// The drives, or a standard folder's name, and whether it is seen.
    pub known: BTreeMap<String, bool>,
    /// The user's own folders of the host.
    pub folders: Vec<PathBuf>,
}

impl Chosen {
    /// What `text` of a settings file says. A line this build does not know is left out.
    pub fn parse(text: &str) -> Chosen {
        let mut chosen = Chosen::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("folder", path)) => chosen.add(Path::new(path)),
                Some((name, value)) if is_known(name) => {
                    chosen.known.insert(name.to_owned(), value == "on");
                }
                _ => {}
            }
        }
        chosen
    }

    fn to_text(&self) -> String {
        let known = self
            .known
            .iter()
            .map(|(name, on)| format!("{name}={}\n", if *on { "on" } else { "off" }));
        let folders = self
            .folders
            .iter()
            .map(|path| format!("folder={}\n", path.display()));
        known.chain(folders).collect()
    }

    /// What the user chose for the distribution `id`.
    pub fn read(state: &Path, id: &str) -> Chosen {
        let text = std::fs::read_to_string(layout::settings(state, id)).unwrap_or_default();
        Chosen::parse(&text)
    }

    pub fn write(&self, state: &Path, id: &str) -> io::Result<()> {
        let path = layout::settings(state, id);
        dsx_files::file_write::replace_in_new_folder(&path, self.to_text().as_bytes(), "new")
    }

    fn add(&mut self, path: &Path) {
        if path.is_absolute() && !self.folders.iter().any(|known| known == path) {
            self.folders.push(path.to_owned());
        }
    }

    /// Turns the drives, a standard folder or a folder of the user's on or off.
    pub fn set(&mut self, what: &str, on: bool) -> Result<(), String> {
        if let Some(name) = known_name(what) {
            self.known.insert(name.to_owned(), on);
            return Ok(());
        }
        let path = Path::new(what);
        if !path.is_absolute() || what.contains(['\n', '\r']) {
            return Err(format!(
                "{what:?} is neither {ALL_DRIVES}, one of {}, nor the whole path of a folder",
                FOLDERS.join(", ")
            ));
        }
        if on {
            if !path.is_dir() {
                return Err(format!("{what} is not a folder"));
            }
            self.add(path);
        } else {
            self.folders.retain(|known| known != path);
        }
        Ok(())
    }

    /// Whether `name` (the drives or a standard folder) is seen.
    pub fn is_on(&self, name: &str, sandbox: bool) -> bool {
        self.known.get(name).copied().unwrap_or(!sandbox)
    }
}

fn known_name(what: &str) -> Option<&'static str> {
    std::iter::once(ALL_DRIVES)
        .chain(FOLDERS)
        .find(|name| name.eq_ignore_ascii_case(what))
}

fn is_known(name: &str) -> bool {
    known_name(name) == Some(name)
}

/// One folder of the host's as a distribution sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Folder {
    /// The name the kernel mounts it by.
    name: String,
    path: PathBuf,
    place: Place,
}

/// What one distribution sees of the host's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shares {
    drives: bool,
    folders: Vec<Folder>,
}

impl Shares {
    /// What the distribution `id` sees when it starts now.
    pub fn read(state: &Path, id: &str) -> Shares {
        let host = host_folders();
        let find = |name: &str| host.as_ref().and_then(|host| host.folder(name));
        Shares::of(&Chosen::read(state, id), super::is_sandbox(), &find)
    }

    fn of(chosen: &Chosen, sandbox: bool, standard: &dyn Fn(&str) -> Option<PathBuf>) -> Shares {
        let mut folders: Vec<Folder> = Vec::new();
        let mut add = |path: PathBuf, place: Place| {
            // Two of one name would be mounted over each other: the first is seen.
            if path.is_dir() && !folders.iter().any(|known| known.place == place) {
                let name = format!("{FOLDER}{:016x}", number(path.to_string_lossy().as_bytes()));
                folders.push(Folder { name, path, place });
            }
        };
        for name in FOLDERS {
            if chosen.is_on(name, sandbox) {
                if let Some(path) = standard(name) {
                    add(path, Place::Standard(name.to_owned()));
                }
            }
        }
        for path in &chosen.folders {
            if let Some(name) = path.file_name() {
                let name = name.to_string_lossy().into_owned();
                add(path.clone(), Place::Named(name));
            }
        }
        Shares {
            drives: chosen.is_on(ALL_DRIVES, sandbox),
            folders,
        }
    }

    /// The host's file or folder `path` as the guest is told of it: the name the kernel mounts
    /// the folder it is in by, and the way from there.
    pub fn told(&self, path: &Path) -> Option<String> {
        self.told_with(path, &dsx_files::folder::every_drive)
    }

    fn told_with(
        &self,
        path: &Path,
        every_drive: &dyn Fn() -> Vec<(String, PathBuf)>,
    ) -> Option<String> {
        let below = |name: &str, first: Option<&str>, root: &Path| {
            let rest = path.strip_prefix(root).ok()?;
            let names: Option<Vec<&str>> = first
                .map(Some)
                .into_iter()
                .chain(rest.iter().map(|name| name.to_str()))
                .collect();
            Some(format!("{name}:{}", names?.join("/")))
        };
        // The folder the file is deepest in, so its owner and mode are the same however it is
        // opened.
        let mut folders: Vec<&Folder> = self.folders.iter().collect();
        folders.sort_by_key(|folder| std::cmp::Reverse(folder.path.components().count()));
        if let Some(told) = folders
            .iter()
            .find_map(|folder| below(&folder.name, None, &folder.path))
        {
            return Some(told);
        }
        if !self.drives {
            return None;
        }
        let mut drives = every_drive();
        drives.sort_by_key(|(_, root)| std::cmp::Reverse(root.components().count()));
        drives
            .iter()
            .find_map(|(name, root)| below(DRIVES, Some(name), root))
    }
}

/// The user's standard folders on this host.
fn host_folders() -> Option<Box<dyn ShareHost>> {
    #[cfg(windows)]
    {
        let sid = dsx_base::user::current_user_sid().ok()?;
        Some(Box::new(dsx_files::file_share::host::UserFolders::new(
            &sid,
        )))
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: it takes nothing and cannot fail.
        let uid = unsafe { libc::getuid() };
        let folders = dsx_files::file_share::host::UserFolders::for_uid(uid).ok()?;
        Some(Box::new(folders))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?.into();
        Some(Box::new(dsx_files::file_share::host::MacFolders { home }))
    }
}

/// What the kernel's process and the guest are told of all this.
pub fn given(all: &AllShares) -> Given {
    let mut given = Given::default();
    if all.values().any(|shares| shares.drives) {
        given.folders.push((DRIVES.into(), EVERY_DRIVE.into()));
    }
    for (id, shares) in all {
        if shares.drives {
            let distribution = id.clone();
            given.words.push(Seen::Drives { distribution }.word());
        }
        for folder in &shares.folders {
            // One folder that two distributions see is one of the kernel's.
            let known = (folder.name.clone(), folder.path.clone());
            if !given.folders.contains(&known) {
                given.folders.push(known);
            }
            let seen = Seen::Folder {
                distribution: id.clone(),
                folder: folder.name.clone(),
                place: folder.place.clone(),
            };
            given.words.push(seen.word());
        }
    }
    given
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("dsl-shares-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn x_fr21_a_sandbox_sees_nothing_until_it_is_turned_on() {
        let documents = folder("a");
        let standard = |name: &str| (name == "Documents").then(|| documents.clone());
        let new = Chosen::default();
        assert_eq!(Shares::of(&new, true, &standard), Shares::default());
        let seen = Shares::of(&new, false, &standard);
        assert!(seen.drives);
        assert_eq!(seen.folders.len(), 1);

        let mut chosen = Chosen::default();
        chosen.set("documents", true).unwrap();
        let seen = Shares::of(&chosen, true, &standard);
        assert!(!seen.drives);
        assert_eq!(seen.folders[0].place, Place::Standard("Documents".into()));
        std::fs::remove_dir_all(documents).unwrap();
    }

    #[test]
    fn x_fr20_each_distribution_has_its_own_choices() {
        let state = folder("b");
        let mut chosen = Chosen::default();
        chosen.set("Music", false).unwrap();
        chosen.set(state.to_str().unwrap(), true).unwrap();
        chosen.write(&state, "one").unwrap();
        assert_eq!(Chosen::read(&state, "one"), chosen);
        assert_eq!(Chosen::read(&state, "two"), Chosen::default());
        chosen.set(state.to_str().unwrap(), false).unwrap();
        assert!(chosen.folders.is_empty());
        assert!(chosen.set("work", true).is_err());
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn x_fr21_a_folder_two_distributions_see_is_shared_once() {
        let work = folder("c");
        let mut chosen = Chosen::default();
        chosen.set(work.to_str().unwrap(), true).unwrap();
        let shares = Shares::of(&chosen, true, &|_| None);
        let all: AllShares = [("a", shares.clone()), ("b", shares.clone())]
            .map(|(id, shares)| (id.to_owned(), shares))
            .into();
        let given = given(&all);
        assert_eq!(given.folders.len(), 1);
        assert_eq!(given.words.len(), 2);

        let inside = work.join("x").join("y.txt");
        let told = shares.told_with(&inside, &Vec::new).unwrap();
        assert_eq!(told, format!("{}:x/y.txt", given.folders[0].0));
        assert_eq!(shares.told_with(&std::env::temp_dir(), &Vec::new), None);
        std::fs::remove_dir_all(work).unwrap();
    }

    #[test]
    fn x_fr21_a_file_of_a_drive_is_told_by_the_drives_name() {
        let shares = Shares {
            drives: true,
            folders: Vec::new(),
        };
        let root = std::env::temp_dir();
        let drives = || vec![("c".to_owned(), root.clone())];
        let told = shares.told_with(&root.join("a b").join("c.txt"), &drives);
        assert_eq!(told.as_deref(), Some("drives:c/a b/c.txt"));
    }
}
