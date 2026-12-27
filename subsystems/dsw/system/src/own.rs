//! The files of this computer's own system, for a guest.
//!
//! The guest gets the system's programs and libraries where they are, to read. It gets nothing that
//! belongs to this computer's users or says anything of them: the settings of this system hold its
//! accounts, its secrets and what every user installed, so no file of them is ever opened. The guest has those
//! of a new system: made of what the parts of this one say ([`crate::parts`]), or out of an image of the same
//! release. Where neither is given there are the few of our own that a kernel's first steps ask for
//! ([`dsw_nt::made`]).

use std::path::{Path, PathBuf};

use dsw_nt::linked::{Files, Program};
use dsw_nt::made;
use dsw_nt::release::Release;

use crate::checked::Checked;
use crate::folder;

/// This computer's system in `folder`, which is `release`.
pub struct Own {
    pub folder: PathBuf,
    pub release: Release,
    /// Which of its programs were found to be its maker's.
    pub checked: Checked,
    /// Where the settings of a new system are.
    pub settings: Option<Box<dyn Files>>,
}

impl Own {
    /// Has the guest begin with the settings of `image`, which is a system of the same release: they name the
    /// parts of the release that they belong to.
    pub fn with_settings(mut self, image: Box<dyn Files>) -> Result<Own, String> {
        let release = image.release()?;
        if release != self.release {
            return Err(format!(
                "the image has the settings of {}, and this computer's system is {}",
                release.name, self.release.name
            ));
        }
        self.settings = Some(image);
        Ok(self)
    }
}

/// The files with the settings: of the system itself, and of its programs.
const SYSTEM: &str = "system";
const SOFTWARE: &str = "software";

/// Where a guest's files may come from: the libraries, the drivers, and the maker's lists of faults of computers and
/// of drivers.
const PLACES: [&str; 4] = ["System32", "System32/drivers", "INF", "apppatch"];

impl Own {
    /// The program at `path`, which its maker signed. Nobody writes to it while it is looked at and read.
    #[cfg(windows)]
    fn signed(&self, path: &Path) -> dsw_nt::Result<Program> {
        use std::io::Read;
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let failed = |why: std::io::Error| format!("reading {}: {why}", path.display());
        let mut open = std::fs::OpenOptions::new();
        let mut file = open
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .map_err(failed)?;
        let identity = crate::identity::of(&file).map_err(failed)?;
        if !self.checked.has(path, &identity) {
            let done = crate::signed::check(&file, path);
            done.map_err(|why| format!("{} is not to be started: {why}", path.display()))?;
            // It is only slower where this cannot be kept.
            if let Err(why) = self.checked.add(path, identity) {
                eprintln!("{why}");
            }
        }
        let mut bytes = Vec::new();
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(0)).map_err(failed)?;
        file.read_to_end(&mut bytes).map_err(failed)?;
        Ok(Program {
            bytes,
            is_checked: true,
        })
    }

    /// No other host has a system of its own that a guest gets.
    #[cfg(not(windows))]
    fn signed(&self, path: &Path) -> dsw_nt::Result<Program> {
        Err(format!(
            "{}: only Windows says who signed it",
            path.display()
        ))
    }
}

impl Files for Own {
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        match (name, &self.settings) {
            (SYSTEM | SOFTWARE, Some(settings)) => settings.file(name),
            (SYSTEM, None) => Some(made::system()),
            (SOFTWARE, None) => Some(made::software(&self.release)),
            _ => folder::read(&self.folder, &PLACES, name),
        }
    }

    /// It was found out before, and the settings are of the same one.
    fn release(&self) -> dsw_nt::Result<Release> {
        Ok(self.release)
    }

    fn folder(&self, name: &str) -> &'static str {
        folder::has(&self.folder, name)
    }

    fn program(&self, name: &str) -> dsw_nt::Result<Option<Program>> {
        let found = folder::place(&self.folder, &PLACES, name);
        found.map(|file| self.signed(&file)).transpose()
    }

    fn driver(&self, path: &str) -> dsw_nt::Result<Option<Program>> {
        let found = folder::driver(&self.folder, path);
        found.map(|file| self.signed(&file)).transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::hive::Hive;
    use dsw_nt::release;
    use std::fs;

    #[test]
    fn w_fr4_a_guest_has_this_systems_programs_and_none_of_its_settings() {
        let top = std::env::temp_dir().join(format!("dsw-own-{}", std::process::id()));
        fs::create_dir_all(top.join("System32/config")).unwrap();
        fs::create_dir_all(top.join("System32/drivers")).unwrap();
        fs::create_dir_all(top.join("INF")).unwrap();
        for (file, text) in [
            ("System32/ntoskrnl.exe", "kernel"),
            ("System32/drivers/tm.sys", "driver"),
            ("INF/errata.inf", "faults"),
            ("System32/config/SYSTEM", "of the host"),
            ("System32/config/SAM", "of its users"),
        ] {
            fs::write(top.join(file), text).unwrap();
        }
        let before = everything(&top);
        let own = Own {
            folder: top.clone(),
            release: release::SUPPORTED[0],
            checked: Checked::read(top.with_extension("kept")),
            settings: None,
        };
        assert_eq!(own.file("ntoskrnl.exe").unwrap(), b"kernel");
        assert_eq!(own.file("tm.sys").unwrap(), b"driver");
        assert_eq!(own.file("errata.inf").unwrap(), b"faults");
        assert_eq!(own.file("sam"), None);
        // What nobody signed is not started, and nothing is kept of it.
        let why = own.program("ntoskrnl.exe").unwrap_err();
        assert!(why.contains("ntoskrnl.exe"), "{why}");
        assert!(own.driver(r"System32\drivers\tm.sys").is_err());
        assert_eq!(own.driver(r"System32\drivers\none.sys"), Ok(None));
        assert!(!top.with_extension("kept").exists());
        let settings = own.file("system").unwrap();
        assert!(Hive::read(&settings).unwrap().key("Select").is_some());
        let programs = own.file("software").unwrap();
        let hive = Hive::read(&programs).unwrap();
        assert_eq!(release::of(&hive), Ok(own.release));
        // With an image the settings are the maker's, and the programs are still this computer's.
        let image = |software: Vec<u8>| -> Box<dyn Files> { Box::new(Image(software)) };
        let release = &release::SUPPORTED[0];
        let own = own.with_settings(image(made::software(release))).unwrap();
        assert_eq!(own.file("system").unwrap(), b"the maker's");
        assert_eq!(own.file("ntoskrnl.exe").unwrap(), b"kernel");
        let own = Own {
            settings: None,
            ..own
        };
        assert!(own.with_settings(image(b"none".to_vec())).is_err());
        // Nothing there is another than before.
        assert_eq!(everything(&top), before);
        fs::remove_dir_all(top).unwrap();
    }

    /// An image with these settings of its programs.
    struct Image(Vec<u8>);

    impl Files for Image {
        fn file(&self, name: &str) -> Option<Vec<u8>> {
            match name {
                SOFTWARE => Some(self.0.clone()),
                _ => Some(b"the maker's".to_vec()),
            }
        }
    }

    fn everything(top: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut all = Vec::new();
        let mut waiting = vec![top.to_owned()];
        while let Some(folder) = waiting.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    waiting.push(path);
                } else {
                    all.push((path.clone(), fs::read(path).unwrap()));
                }
            }
        }
        all.sort();
        all
    }
}
