//! The folder `dsl shell` starts in: the host's current folder as the distribution has it, or the
//! one `--cd` names.
//!
//! The paths are the core's rule between host and guest ([`to_guest_path`]). What is in a drive is
//! under `/mnt`, as with `wsl.exe`. A folder the distribution sees while it does not see the
//! drives has a place in the user's home that only the guest knows, so it is named to the guest by
//! the name the kernel mounts it by.

use std::cmp::Reverse;
use std::path::{Path, PathBuf, MAIN_SEPARATOR};

use dsx_files::file_share::FOLDERS;
use dsx_process::terminal::{to_guest_path, PathPlaces, SharedFolder, Sharing};

use super::shares::{host_folders, Chosen, Shares};

/// Where the guest has the drives.
const DRIVES_AT: &str = "/mnt";

/// The folder a shell is asked to start in, as the local API says it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    /// Empty for the user's home in the guest.
    pub at: String,
    /// Whether the shell starts in the home, and says so, when the guest has no such folder.
    pub or_home: bool,
}

/// What of the host's one distribution sees, and how the host writes its paths.
pub struct Places {
    /// The name of each drive, and where it is.
    drives: Vec<(String, PathBuf)>,
    drives_on: bool,
    /// The folders it sees: the name the kernel mounts each by, and where it is.
    seen: Vec<(String, PathBuf)>,
    /// The standard folders that are turned off.
    off: Vec<(String, PathBuf)>,
    /// The host user's home.
    home: Option<String>,
    separator: char,
}

impl Places {
    /// What a distribution sees for which the user chose this.
    pub fn of(chosen: &Chosen) -> Places {
        let shares = Shares::now(chosen);
        let host = host_folders();
        let off = FOLDERS
            .iter()
            .filter(|name| !chosen.is_on(name, super::is_sandbox()))
            .filter_map(|name| Some((name.to_string(), host.as_ref()?.folder(name)?)))
            .collect();
        Places {
            drives: dsx_files::folder::every_drive(),
            drives_on: shares.drives(),
            seen: shares
                .mounted()
                .map(|(name, path)| (name.to_owned(), path.to_owned()))
                .collect(),
            off,
            home: std::env::var("HOME").ok(),
            separator: MAIN_SEPARATOR,
        }
    }

    /// The guest's path for the host's `path`, or why the guest does not see it.
    fn guest(&self, path: &str) -> Result<String, String> {
        // The deepest first: a drive may be in another's folders, and so may a shared folder.
        let deepest = |folders: &[(String, PathBuf)], sharing: Sharing| {
            let mut folders: Vec<SharedFolder> = folders
                .iter()
                .map(|(name, root)| SharedFolder {
                    name: name.clone(),
                    host: root.to_string_lossy().into_owned(),
                    sharing: sharing.clone(),
                })
                .collect();
            folders.sort_by_key(|folder| Reverse(Path::new(&folder.host).components().count()));
            folders
        };
        let places = |root: &str, shared| PathPlaces {
            view_root: None,
            shared_roots: vec![root.to_owned()],
            shared,
            separator: self.separator,
        };
        if self.drives_on {
            let drives = places(DRIVES_AT, deepest(&self.drives, Sharing::On));
            if let Ok(guest) = to_guest_path(path, &drives) {
                return Ok(guest);
            }
        }
        // What is seen comes before what is off: a folder that is off may be in one that is seen.
        let mut folders = deepest(&self.seen, Sharing::On);
        folders.extend(deepest(&self.off, Sharing::Off));
        if !self.drives_on {
            folders.extend(deepest(&self.drives, Sharing::Off));
        }
        let guest = to_guest_path(path, &places("", folders))?;
        // `/share-1a2b/a/b`, which the guest is told as `share-1a2b:a/b`.
        let told = guest.trim_start_matches('/');
        let (name, below) = told.split_once('/').unwrap_or((told, ""));
        Ok(format!("{name}:{below}"))
    }

    /// Whether the host's folder `path`, outside the host user's home, is what a path that begins
    /// with `/` means: one in a shared folder, or on a drive that is not the one at `/`. That one
    /// has every path of the host's, and those are the guest's to name.
    fn is_the_hosts(&self, path: &str) -> bool {
        let drives = self
            .drives
            .iter()
            .filter(|(_, root)| root.parent().is_some());
        drives
            .chain(&self.seen)
            .any(|(_, root)| Path::new(path).starts_with(root))
    }

    /// Where the shell starts when `--cd` names no folder, and why that is the home instead of
    /// the host's current folder.
    pub fn current(&self, current: Result<PathBuf, String>) -> (Folder, Option<String>) {
        let guest = current.and_then(|path| match path.to_str() {
            Some(path) => self.guest(path),
            None => Err(format!("{} is not text", path.display())),
        });
        match guest {
            Ok(at) => (Folder { at, or_home: true }, None),
            Err(why) => (Folder::default(), Some(why)),
        }
    }

    /// The folder `--cd` names: one of the guest's, `~` or below it, or one of the host's. An
    /// error for a folder of the host's that is not there or that the guest does not see.
    pub fn chosen(&self, cd: &str) -> Result<Folder, String> {
        self.chosen_with(cd, &host_folder)
    }

    /// `host` gives the whole path of a folder of the host's, and `None` for what is none.
    fn chosen_with(
        &self,
        cd: &str,
        host: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Folder, String> {
        let at = |at: String| Ok(Folder { at, or_home: false });
        // Where a host's paths begin with a drive or with two separators, `/` is the guest's.
        let backslash = self.separator == '\\';
        if cd == "~" || cd.starts_with("~/") || (backslash && cd.starts_with("~\\")) {
            return at(cd.replace(self.separator, "/"));
        }
        if backslash && cd.starts_with('/') && !cd.starts_with("//") {
            return at(cd.to_owned());
        }
        if !backslash && cd.starts_with('/') {
            // Both write paths so here. The host's shell makes its own home of a `~` that was
            // typed without quotes, which is the guest's home all the same.
            let home = self.home.as_deref().map(|home| home.trim_end_matches('/'));
            if home == Some(cd.trim_end_matches('/')) {
                return at("~".to_owned());
            }
            let below = home.and_then(|home| cd.strip_prefix(home)?.strip_prefix('/'));
            if let Some(path) = host(cd) {
                if below.is_some() {
                    if let Ok(guest) = self.guest(&path) {
                        return at(guest);
                    }
                } else if self.is_the_hosts(&path) {
                    return at(self.guest(&path)?);
                }
            }
            return at(below.map_or_else(|| cd.to_owned(), |below| format!("~/{below}")));
        }
        let path = host(cd).ok_or_else(|| format!("{cd} is not a folder on this computer"))?;
        at(self.guest(&path)?)
    }
}

fn host_folder(path: &str) -> Option<String> {
    // Without `..`, which would lead out of what the path begins with. Windows takes it out of
    // the text, where resolving the path would give it another form.
    let whole = if cfg!(windows) {
        std::path::absolute(path).ok()?
    } else {
        std::fs::canonicalize(path).ok()?
    };
    whole
        .is_dir()
        .then(|| whole.into_os_string().into_string())?
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(of: &[(&str, &str)]) -> Vec<(String, PathBuf)> {
        of.iter()
            .map(|(name, path)| (name.to_string(), path.into()))
            .collect()
    }

    fn windows(drives_on: bool) -> Places {
        Places {
            drives: folders(&[("c", r"C:\"), ("d", r"D:\")]),
            drives_on,
            seen: Vec::new(),
            off: Vec::new(),
            home: None,
            separator: '\\',
        }
    }

    fn unix() -> Places {
        Places {
            drives: folders(&[("usb", "/media/me/usb")]),
            drives_on: true,
            seen: folders(&[("share-1", "/home/me/Documents")]),
            off: folders(&[("Music", "/home/me/Music")]),
            home: Some("/home/me".into()),
            separator: '/',
        }
    }

    fn now(places: &Places, path: &str) -> (Folder, Option<String>) {
        places.current(Ok(path.into()))
    }

    fn folder(at: &str, or_home: bool) -> Folder {
        Folder {
            at: at.into(),
            or_home,
        }
    }

    #[test]
    fn lfr12_the_current_folder_is_the_one_the_guest_has_it_as() {
        let places = windows(true);
        for (host, guest) in [
            (r"D:\work", "/mnt/d/work"),
            (r"d:\Work\a b", "/mnt/d/Work/a b"),
            (r"C:\", "/mnt/c"),
        ] {
            assert_eq!(now(&places, host), (folder(guest, true), None), "{host}");
        }
    }

    #[test]
    fn lfr12_a_shared_folder_is_named_as_the_kernel_mounts_it_while_the_drives_are_off() {
        let mut places = windows(false);
        places.seen = folders(&[("share-1", r"D:\work")]);
        assert_eq!(
            now(&places, r"d:\WORK\sub\x"),
            (folder("share-1:sub/x", true), None)
        );
        assert_eq!(now(&places, r"D:\work").0, folder("share-1:", true));
        assert_eq!(now(&unix(), "/home/me/Documents/a").0.at, "share-1:a");
        assert_eq!(now(&unix(), "/media/me/usb/a").0.at, "/mnt/usb/a");
    }

    #[test]
    fn lfr12_a_folder_the_guest_does_not_see_opens_the_home_and_says_why() {
        let mut places = windows(false);
        places.seen = folders(&[("share-1", r"D:\work")]);
        for (path, word) in [
            (r"D:\other", "sharing is off"),
            (r"\\server\share\a", "not in a folder"),
        ] {
            let (at, why) = now(&places, path);
            let why = why.unwrap();
            assert_eq!(at, Folder::default(), "{path}");
            assert!(why.contains(word) && !why.contains('\n'), "{why}");
        }
        assert!(now(&unix(), "/home/me/Music").1.unwrap().contains("Music"));
        let (at, why) = places.current(Err("the current folder is gone".into()));
        assert_eq!((at, why.is_some()), (Folder::default(), true));
    }

    #[test]
    fn lfr12_cd_takes_the_home_a_guest_path_and_a_host_path() {
        let places = windows(true);
        let host = |path: &str| (path == "sub").then(|| r"D:\work\sub".to_owned());
        let cd = |cd: &str| places.chosen_with(cd, &host);
        assert_eq!(cd("~"), Ok(folder("~", false)));
        assert_eq!(cd(r"~\a"), Ok(folder("~/a", false)));
        assert_eq!(cd("/usr/share"), Ok(folder("/usr/share", false)));
        assert_eq!(cd("sub"), Ok(folder("/mnt/d/work/sub", false)));
    }

    #[test]
    fn lfr12_cd_to_a_folder_that_is_not_there_or_not_seen_fails() {
        let none = |_: &str| None;
        assert!(windows(true).chosen_with(r"D:\no", &none).is_err());
        let unseen = |_: &str| Some(r"D:\work".to_owned());
        let why = windows(false).chosen_with(r"D:\work", &unseen);
        assert!(why.unwrap_err().contains("sharing is off"));
        assert!(unix().chosen_with("no", &none).is_err());
    }

    #[test]
    fn lfr12_a_path_from_the_root_is_the_guests_though_the_drive_at_the_root_is_seen() {
        let mut places = unix();
        places.drives.extend(folders(&[("HD", "/")]));
        let host = |path: &str| Some(path.to_owned());
        let cd = |cd: &str| places.chosen_with(cd, &host);
        for guests in ["/etc", "/usr/src", "/tmp", "/opt/work", "/"] {
            assert_eq!(cd(guests), Ok(folder(guests, false)), "{guests}");
        }
        for (of_the_host, guest) in [
            ("/home/me", "~"),
            ("/home/me/x", "/mnt/HD/home/me/x"),
            ("/media/me/usb/a", "/mnt/usb/a"),
        ] {
            assert_eq!(cd(of_the_host), Ok(folder(guest, false)), "{of_the_host}");
        }
        // A relative path is the host's wherever it leads.
        let there = |_: &str| Some("/opt/work".to_owned());
        assert_eq!(
            places.chosen_with(".", &there),
            Ok(folder("/mnt/HD/opt/work", false))
        );
        // With the drives off, a shared folder is still the host's, and so is another drive,
        // which is not seen then.
        places.drives_on = false;
        places.seen = folders(&[("share-2", "/srv/shared")]);
        let cd = |cd: &str| places.chosen_with(cd, &host);
        assert_eq!(cd("/srv/shared/a"), Ok(folder("share-2:a", false)));
        assert_eq!(cd("/etc"), Ok(folder("/etc", false)));
        assert!(cd("/media/me/usb").is_err());
    }

    #[test]
    fn lfr12_cd_of_a_posix_host_is_the_hosts_folder_the_guest_sees_or_the_guests() {
        let places = unix();
        let host = |path: &str| Some(path.to_owned());
        for (cd, guest) in [
            ("/home/me", "~"),
            ("/home/me/", "~"),
            ("/home/me/Documents/a", "share-1:a"),
            ("/media/me/usb", "/mnt/usb"),
            ("/home/me/Music", "~/Music"),
            ("/usr/share", "/usr/share"),
        ] {
            assert_eq!(
                places.chosen_with(cd, &host),
                Ok(folder(guest, false)),
                "{cd}"
            );
        }
        // One that only the guest has, which the host's shell read from `~/x`.
        let none = |_: &str| None;
        assert_eq!(places.chosen_with("/home/me/x", &none).unwrap().at, "~/x");
    }
}
