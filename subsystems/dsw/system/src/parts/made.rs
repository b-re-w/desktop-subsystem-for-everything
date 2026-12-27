//! The settings of a new system, made once and kept for the guest.
//!
//! Making them reads all files that tell of parts, so it is done when they are first asked for and not at every
//! start. What was made says of which state of the computer's system it is. Every part or package that comes or
//! goes changes that state, and then they are made anew.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use dsw_nt::linked::Files;
use dsw_nt::made::{add_to_software, add_to_system};
use dsw_nt::release::Release;
use dsw_nt::settings::Settings;

use super::chosen::{choose, Part};
use super::packed::common;
use super::says::File;
use super::{Installed, Store, Told};

/// The settings that the parts of a system say.
#[derive(Default)]
pub struct New {
    pub system: Settings,
    pub software: Settings,
    /// How many parts it has.
    pub parts: usize,
    /// How many values they say that are not understood here, and so are missing.
    pub left: usize,
}

/// The settings of a new system of `edition` that has the parts that `store` tells of.
pub fn settings(store: &dyn Store, edition: &str) -> Result<New, String> {
    let unpacker = store.unpacker();
    let unpacker = unpacker.map_err(|why| format!("the library that unpacks its files: {why}"))?;
    let common = common(&unpacker)?;
    let parts = choose(store, &common, edition)?;
    let mut new = New {
        parts: parts.len(),
        ..New::default()
    };
    // Where two say something else of the same, the one for programs of 64 bits holds.
    let (order, others): (Vec<_>, Vec<_>) = parts.into_iter().partition(Part::is_short);
    for part in order.into_iter().chain(others) {
        new.left += part.left;
        for one in part.says {
            match one.file {
                File::System => one.put(&mut new.system),
                File::Software => one.put(&mut new.software),
            }
        }
    }
    Ok(new)
}

/// The files of a guest's settings, as whoever starts it asks for them.
const SYSTEM: &str = "system";
const SOFTWARE: &str = "software";
/// What says of which state they are.
const STATE: &str = "state";

/// The settings for a guest that uses this computer's system.
pub struct Made {
    installed: Installed,
    release: Release,
    edition: String,
    /// Where they are kept.
    folder: PathBuf,
    is_there: OnceLock<Result<(), String>>,
}

impl Made {
    /// For the system in `system`, which is `release` in `edition`. They are kept in `folder`.
    pub fn new(system: PathBuf, release: Release, edition: String, folder: PathBuf) -> Self {
        Self {
            installed: Installed(system),
            release,
            edition,
            folder,
            is_there: OnceLock::new(),
        }
    }

    /// What tells one state of the computer's system from another: a folder's time changes with every file that
    /// comes or goes.
    fn state(&self) -> io::Result<String> {
        /// Raised when the same files are to give other settings.
        const FORM: u32 = 1;
        let mut state = format!("{FORM} {} {}", self.release.build, self.edition);
        for told in [Told::Parts, Told::Packages] {
            let changed = fs::metadata(self.installed.folder(told))?.modified()?;
            let changed = changed.duration_since(UNIX_EPOCH).unwrap_or_default();
            state.push_str(&format!(" {}", changed.as_nanos()));
        }
        Ok(state)
    }

    fn make(&self) -> Result<(), String> {
        let state = self.state();
        let state = state.map_err(|why| format!("when its parts last changed: {why}"))?;
        let kept = |why: io::Error| format!("keeping them in {}: {why}", self.folder.display());
        let said = self.folder.join(STATE);
        let is_same = fs::read_to_string(&said).is_ok_and(|said| said == state);
        if is_same
            && [SYSTEM, SOFTWARE]
                .iter()
                .all(|name| self.folder.join(name).is_file())
        {
            return Ok(());
        }
        let mut new = settings(&self.installed, &self.edition)?;
        add_to_system(&mut new.system);
        add_to_software(&mut new.software, &self.release);
        fs::create_dir_all(&self.folder).map_err(kept)?;
        // It is said last what they are of, so that a half of them is never taken for all.
        match fs::remove_file(&said) {
            Err(why) if why.kind() != io::ErrorKind::NotFound => return Err(kept(why)),
            _ => {}
        }
        for (name, settings) in [(SYSTEM, new.system), (SOFTWARE, new.software)] {
            put(
                &self.folder.join(name),
                &settings.file(&name.to_uppercase()),
            )
            .map_err(kept)?;
        }
        put(&said, state.as_bytes()).map_err(kept)
    }
}

/// Writes beside `path` first, so that nobody ever reads a half.
fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let fresh = path.with_extension(format!("new-{}", std::process::id()));
    fs::write(&fresh, bytes).and_then(|()| fs::rename(&fresh, path))
}

impl Files for Made {
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        if !matches!(name, SYSTEM | SOFTWARE) {
            return None;
        }
        let is_there = self.is_there.get_or_init(|| self.make());
        let read = is_there.clone().and_then(|()| {
            let read = fs::read(self.folder.join(name));
            read.map_err(|why| why.to_string())
        });
        read.map_err(|why| eprintln!("the settings of a new system: {why}"))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Image;
    use crate::parts::testing;
    use dsw_nt::hive::{Hive, Key};
    use dsw_nt::release;
    use std::collections::BTreeMap;

    type Value = (u32, Vec<u8>);
    /// Settings in a file, each key by its path in small letters.
    type Flat = BTreeMap<String, BTreeMap<String, Value>>;

    fn flat(file: &[u8]) -> Flat {
        fn add(key: &Key<'_>, path: String, into: &mut Flat) {
            let values = key.values().unwrap().into_iter();
            let values = values.map(|(name, kind, bytes)| (name.to_lowercase(), (kind, bytes)));
            for below in key.keys().unwrap() {
                add(
                    &below,
                    format!(r"{path}\{}", below.name().to_lowercase()),
                    into,
                );
            }
            into.insert(path, values.collect());
        }
        let mut all = Flat::new();
        let hive = Hive::read(file).unwrap();
        add(&hive.key("").unwrap(), String::new(), &mut all);
        all
    }

    /// The services that are started with the kernel: what each is, but for its place among the others.
    fn started_first(all: &Flat) -> BTreeMap<String, Vec<Option<Value>>> {
        const SERVICES: &str = r"\controlset001\services\";
        const FIRST: [u8; 4] = [0; 4];
        let services = all.iter().filter_map(|(path, values)| {
            let name = path
                .strip_prefix(SERVICES)
                .filter(|name| !name.contains('\\'))?;
            let (_, start) = values.get("start")?;
            let what = ["type", "errorcontrol", "group", "imagepath"];
            let what = what.map(|name| values.get(name).cloned());
            (*start == FIRST).then(|| (name.to_owned(), what.to_vec()))
        });
        services.collect()
    }

    /// Of the maker's settings, how much is the same here, is missing and is something else.
    #[derive(Debug, Default)]
    struct Compared {
        keys: usize,
        keys_missing: usize,
        keys_more: usize,
        same: usize,
        missing: usize,
        other: usize,
    }

    fn compare(real: &Flat, made: &Flat) -> Compared {
        // The image was put together on a disk of another letter.
        let letter = |bytes: &[u8]| {
            let mut bytes = bytes.to_vec();
            for at in (0..bytes.len().saturating_sub(5)).step_by(2) {
                if bytes[at..at + 6] == *b"X\0:\0\\\0" {
                    bytes[at] = b'C';
                }
            }
            bytes
        };
        let mut all = Compared {
            keys: real.len(),
            keys_more: made.keys().filter(|path| !real.contains_key(*path)).count(),
            ..Compared::default()
        };
        for (path, values) in real {
            let Some(here) = made.get(path) else {
                all.keys_missing += 1;
                continue;
            };
            for (name, (kind, bytes)) in values {
                match here.get(name) {
                    None => all.missing += 1,
                    Some(value) if *value == (*kind, letter(bytes)) => all.same += 1,
                    Some(_) => all.other += 1,
                }
            }
        }
        all
    }

    /// The parts of the image's system, read out of it one after another.
    fn store(system: &crate::image::System<impl crate::image::Bytes>) -> testing::Files {
        let mut store = testing::Files::default();
        let parts = ["Windows", "WinSxS", "Manifests"];
        let packages = ["Windows", "servicing", "Packages"];
        for (path, into) in [(&parts, &mut store.parts), (&packages, &mut store.packages)] {
            for (name, file) in system.all_in(path).unwrap() {
                into.insert(name, file);
            }
        }
        let folders = system.names(&["Windows", "WinSxS"]).unwrap();
        let folder = crate::parts::newest_unpacker(folders).unwrap();
        let unpacker = system.at(&["Windows", "WinSxS", &folder, crate::parts::UNPACKER]);
        store.unpacker = unpacker.unwrap().unwrap();
        store
    }

    #[test]
    #[ignore = "needs the maker's image, whose path is in DSW_IMAGE"]
    fn w_fr4_made_settings_are_those_of_the_makers_image() {
        let image = std::env::var_os("DSW_IMAGE").expect("DSW_IMAGE is the path of an image");
        let system = Image::open(Path::new(&image)).unwrap();
        let system = system.system(crate::kept::EDITION).unwrap();
        let begun = std::time::Instant::now();
        let store = store(&system);
        println!("the image's parts were read in {:?}", begun.elapsed());
        let begun = std::time::Instant::now();
        let mut new = settings(&store, crate::kept::EDITION).unwrap();
        println!(
            "{} parts, {} values not understood, in {:?}",
            new.parts,
            new.left,
            begun.elapsed()
        );
        add_to_system(&mut new.system);
        add_to_software(&mut new.software, &release::SUPPORTED[0]);
        let mut made = [
            flat(&new.system.file("SYSTEM")),
            flat(&new.software.file("SOFTWARE")),
        ];
        let mut real =
            ["system", "software"].map(|name| flat(&system.read(name).unwrap().unwrap()));
        // What is not said by any part: the lists of drivers, which are a file of their own here, and what the
        // installer of parts and apps wrote down of its own work.
        const APART: [&str; 4] = [
            r"\driverdatabase",
            r"\microsoft\windows\currentversion\sidebyside",
            r"\microsoft\windows\currentversion\component based servicing",
            r"\microsoft\windows\currentversion\appx",
        ];
        for all in made.iter_mut().chain(&mut real) {
            all.retain(|path, _| !APART.iter().any(|apart| path.starts_with(apart)));
        }
        for (real, made) in real.iter().zip(&made) {
            let compared = compare(real, made);
            println!("{compared:?}");
            let all = compared.same + compared.missing + compared.other;
            assert!(compared.same * 10 >= all * 9, "{compared:?}");
            let odd = compared.keys_missing + compared.keys_more;
            assert!(odd * 4 <= compared.keys, "{compared:?}");
        }
        let (real, made) = (started_first(&real[0]), started_first(&made[0]));
        let missing: Vec<_> = real
            .keys()
            .filter(|name| !made.contains_key(*name))
            .collect();
        let more: Vec<_> = made
            .keys()
            .filter(|name| !real.contains_key(*name))
            .collect();
        println!("started with the kernel: missing {missing:?}, more {more:?}");
        // One of them is another only when the disk asks for it, and the other is of old notebooks.
        assert_eq!(missing, ["bttflt", "pcmcia"]);
        for (name, what) in &made {
            assert!(real.get(name).is_none_or(|real| real == what), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "reads all parts of this computer's system"]
    fn w_fr4_the_settings_of_this_computers_system_are_made_in_ten_seconds() {
        let windows = crate::facts().windows.unwrap();
        let begun = std::time::Instant::now();
        let new = settings(&Installed(windows.folder), &windows.edition).unwrap();
        let made = begun.elapsed();
        let len = new.system.file("SYSTEM").len() + new.software.file("SOFTWARE").len();
        let all = begun.elapsed();
        println!(
            "{} parts, {} values not understood, {len} bytes: read in {made:?}, all in {all:?}",
            new.parts, new.left
        );
        assert!(!started_first(&flat(&new.system.file("SYSTEM"))).is_empty());
        // As the first start of a guest is felt. The first run after the files changed may take longer: the
        // host's own guard looks at each then.
        assert!(all.as_secs() < 10, "{all:?}");
    }

    #[test]
    fn w_fr4_settings_that_were_made_are_kept_until_the_computers_parts_change() {
        let top = std::env::temp_dir().join(format!("dsw-made-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        let folder = top.join("made");
        let system = top.join("Windows");
        for told in [Told::Parts, Told::Packages] {
            fs::create_dir_all(Installed(system.clone()).folder(told)).unwrap();
        }
        let made = || {
            let release = release::SUPPORTED[0];
            Made::new(
                system.clone(),
                release,
                "Professional".to_owned(),
                folder.clone(),
            )
        };
        // There is nothing to make them of.
        assert_eq!(made().file(SYSTEM), None);
        assert!(!folder.exists());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(SYSTEM), "kept").unwrap();
        fs::write(folder.join(SOFTWARE), "too").unwrap();
        assert_eq!(made().file(SYSTEM), None);
        fs::write(folder.join(STATE), made().state().unwrap()).unwrap();
        assert_eq!(made().file(SYSTEM).unwrap(), b"kept");
        assert_eq!(made().file(SOFTWARE).unwrap(), b"too");
        assert_eq!(made().file("sam"), None);
        let other = Made::new(
            system.clone(),
            release::SUPPORTED[0],
            "Core".to_owned(),
            folder.clone(),
        );
        assert_eq!(other.file(SYSTEM), None);
        fs::remove_dir_all(top).unwrap();
    }
}
