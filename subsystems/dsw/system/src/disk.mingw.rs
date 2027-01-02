//! The guest's disk on a Windows computer: made of this computer's system once, and looked after since.
//!
//! What is kept is where each file has its place ([`Table`]), in a file of the user's own folder of DSW, and how far the
//! host's journal was read. A start reads what the journal has since. Mostly that is nothing of the system's, and then
//! the disk is ready at once. What changed is looked at again, and nothing else.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use dsw_volume::letters;
use dsw_volume::table::Table;
use dsw_volume::volume::Volume;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};

pub use crate::first::Says;
use crate::first::{self, form, keep_table, open_table, Found};
use crate::given::{self, Source};
use crate::journal::{self, Seen};
use crate::listed::{self, Before, Held, Look, FOLDERS};
use crate::parts::made::{alone, put};

/// What says which table is the newest, and up to where the journal was read.
const STATE: &str = "state";
const TABLE: &str = "table-";
const ALONE: &str = "making";
/// What the disk was given beside the files of this computer's system, for each table.
const GIVEN: &str = "given-";
/// Raised when the same files are to give another table.
const VERSION: u32 = 17;

/// The disk while a guest has it, and while it gets ready.
pub type First = first::First<Held>;
pub type Coming = first::Coming<Held>;

/// The disk for a guest that uses the system in `system`, which is kept in `folder`.
pub struct Disk {
    system: PathBuf,
    folder: PathBuf,
    source: Box<dyn Source>,
}

struct State {
    table: u64,
    /// The disk of the host's that the files are on. Their numbers mean something there alone.
    on: u64,
    /// What it was given ([`Source::state`]).
    given: String,
    seen: Option<Seen>,
}

impl State {
    /// Whether what is kept in `folder` was kept by a version of DSW that did so in another way.
    fn is_other(folder: &Path) -> bool {
        let text = fs::read_to_string(folder.join(STATE)).unwrap_or_default();
        let version = text.split_whitespace().next();
        version.is_some_and(|version| version.parse() != Ok(VERSION))
    }

    fn read(folder: &Path) -> Option<State> {
        let text = fs::read_to_string(folder.join(STATE)).ok()?;
        let mut words = text.split_whitespace();
        (words.next()?.parse() == Ok(VERSION)).then_some(())?;
        let (table, on) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
        let given = words.next()?.to_owned();
        let seen = match (words.next(), words.next()) {
            (Some(journal), Some(next)) => Some(Seen {
                journal: journal.parse().ok()?,
                next: next.parse().ok()?,
            }),
            _ => None,
        };
        Some(State {
            table,
            on,
            given,
            seen,
        })
    }

    fn write(&self, folder: &Path) -> io::Result<()> {
        let mut text = format!("{VERSION} {} {} {}", self.table, self.on, self.given);
        if let Some(seen) = self.seen {
            text.push_str(&format!(" {} {}", seen.journal, seen.next));
        }
        put(&folder.join(STATE), text.as_bytes())
    }
}

impl Disk {
    /// It has what `source` gives beside the files of the system.
    pub fn new(system: PathBuf, folder: PathBuf, source: Box<dyn Source>) -> Disk {
        Disk {
            system,
            folder,
            source,
        }
    }

    fn given(&self, number: u64) -> PathBuf {
        self.folder.join(format!("{GIVEN}{number}"))
    }

    fn volume(&self, table: Table, number: u64) -> Volume<Held> {
        Volume {
            table,
            contents: Held::new(self.system.clone(), self.given(number)),
        }
    }

    fn table(&self, number: u64) -> PathBuf {
        self.folder.join(format!("{TABLE}{number}"))
    }

    /// Sees that the disk is as this computer's system is now. Whether there was anything to do.
    pub fn ready(&self, says: Says<'_>) -> Result<bool, String> {
        self.look(says).map(|(_, done)| done)
    }

    /// Gets the disk ready beside what the caller goes on with. `says` is told what goes on, by another thread.
    pub fn begin(self, says: impl Fn(&str) + Send + Sync + 'static) -> Coming {
        self.begin_from(None, says)
    }

    /// As [`Disk::begin`]. With `pinned` it is the disk as it was in that state of the system: a guest wrote to it by the
    /// places it had then.
    fn begin_from(
        self,
        pinned: Option<u64>,
        says: impl Fn(&str) + Send + Sync + 'static,
    ) -> Coming {
        Coming::new(says, move |says| self.look_or(pinned, says))
    }

    fn look_or(&self, pinned: Option<u64>, says: Says<'_>) -> Found<Held> {
        let Some(state) = pinned else {
            let (table, _) = self.look(says)?;
            // It is the newest one, which this has just seen to.
            let state = State::read(&self.folder).map(|state| state.table);
            let state = state.ok_or("the state of the disk was not kept")?;
            return Ok((self.volume(table, state), state));
        };
        let table = open_table(&self.table(state)).map_err(|why| why.to_string())?;
        let table = table.ok_or_else(|| {
            format!("a guest wrote to its disk as it was in the state {state}, which is not there any more")
        })?;
        if State::read(&self.folder).is_some_and(|newest| newest.table != state) {
            says("this computer's Windows has changed since the guest wrote to its disk: it goes on with the files as they were, and one that is another now cannot be read");
        }
        Ok((self.volume(table, state), state))
    }

    /// The state that the guest's writes are of, if it ever wrote.
    fn pinned(&self) -> io::Result<Option<u64>> {
        first::pinned(&self.folder)
    }

    /// The disk, whose volume gets ready beside what the caller goes on with. How large it is, is known at once but for
    /// the very first time.
    pub fn first(self, says: impl Fn(&str) + Send + Sync + 'static) -> Result<First, String> {
        let kept = |why: io::Error| format!("keeping the disk in {}: {why}", self.folder.display());
        fs::create_dir_all(&self.folder).map_err(kept)?;
        let pinned = self
            .pinned()
            .map_err(|why| first::not_open(&self.folder, &why))?;
        let written = first::written_by_guest(&self.folder)?;
        if pinned.is_some() && State::is_other(&self.folder) {
            return Err(format!(
                "the guest's disk is one of an earlier DSW, which this one does not go on with: remove {} to begin anew",
                self.folder.display()
            ));
        }
        let known = |disk: &Disk| {
            let state = pinned.or_else(|| Some(State::read(&disk.folder)?.table));
            let table = disk.table(state?);
            let table = open_table(&table).ok()??;
            Some((table.sectors(), table.serial()))
        };
        let known = known(&self);
        let folder = self.folder.clone();
        let coming = self.begin_from(pinned, says);
        First::open(folder, coming, known, written)
    }

    /// The disk's volume, as this computer's system is now.
    pub fn open(&self, says: Says<'_>) -> Result<Volume<Held>, String> {
        self.look_or(None, says).map(|(volume, _)| volume)
    }

    fn look(&self, says: Says<'_>) -> Result<(Table, bool), String> {
        let kept = |why: io::Error| format!("keeping the disk in {}: {why}", self.folder.display());
        let read = |why: io::Error| format!("reading {}: {why}", self.system.display());
        fs::create_dir_all(&self.folder).map_err(kept)?;
        // Another program may be making it. One of the two is enough.
        let _alone = alone(&self.folder.join(ALONE), says).map_err(kept)?;
        let system = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&self.system)
            .map_err(read)?;
        let on = listed::disk_of(&system).map_err(read)?;
        let given = self.source.state()?;
        let state = State::read(&self.folder).filter(|state| state.on == on);
        let table = state.as_ref().map(|it| open_table(&self.table(it.table)));
        let table = table.transpose().map_err(kept)?.flatten();
        let Some((state, table)) = state.zip(table) else {
            // From here on, so that nothing is missed that changes meanwhile.
            let seen = journal::seen(&system).map_err(read)?;
            says("finding the files of this computer's system for the guest's disk: once, and later only what changed");
            let table = self.make(None, on, given, seen, says)?;
            return Ok((table, true));
        };

        let mut folders = HashSet::new();
        let mut hears = |file: u64, folder: u64| {
            folders.extend(table.by_id(folder));
            // A file has its names in folders of which one is told here.
            if let Some(file) = table.by_id(file) {
                folders.extend(table.names_of(file).into_iter().map(|(folder, _)| folder));
                folders.insert(file);
            }
        };
        let since = state
            .seen
            .map(|seen| journal::changed(&system, seen, &mut hears));
        let now = since.transpose().map_err(read)?.flatten();
        folders.retain(|one| table.node(*one).is_folder);
        if let Some(seen) = now.filter(|_| folders.is_empty() && state.given == given) {
            if state.seen != Some(seen) {
                let seen = Some(seen);
                State { seen, ..state }.write(&self.folder).map_err(kept)?;
            }
            return Ok((table, false));
        }
        let (look, seen) = match now {
            Some(seen) => (Look::At(folders), Some(seen)),
            None => (Look::ByTimes, journal::seen(&system).map_err(read)?),
        };
        let before = Before {
            table: &table,
            look,
        };
        let new = self.make(Some(before), on, given, seen, says)?;
        Ok((new, true))
    }

    /// Makes the table and keeps it, with a number that none before had: a guest may still use one of those.
    fn make(
        &self,
        before: Option<Before<'_>>,
        on: u64,
        state: String,
        seen: Option<Seen>,
        says: Says<'_>,
    ) -> Result<Table, String> {
        let kept = |why: io::Error| format!("keeping the disk in {}: {why}", self.folder.display());
        let number = self.numbers().max().unwrap_or(0) + 1;
        let found = listed::list(&self.system, &FOLDERS, before.as_ref());
        let mut found = found.map_err(|why| format!("reading {}: {why}", self.system.display()))?;
        says(&format!(
            "{} files and folders with {} names: {} folders were read and {} files opened",
            found.tree.nodes.len(),
            found.tree.names.len(),
            found.spent.folders,
            found.spent.opened
        ));
        // What has no path is said of all of them together.
        let left_out = found.left_out.iter();
        for (_, why) in left_out.filter(|(path, _)| path.as_os_str().is_empty()) {
            says(why);
        }
        let given = self.source.given(says)?;
        let folder = self.given(number);
        given::put(&given.files, &folder).map_err(kept)?;
        given::add(&mut found.tree, &given, &folder)?;
        let old = before.as_ref().map(|it| it.table);
        let form = match old {
            Some(old) => old.form(),
            None => {
                let large = fs::read(self.system.join("System32").join(letters::FILE));
                form(&found.tree, &self.folder, large.ok())?
            }
        };
        let file = Table::file(found.tree, form, old)?;
        let path = self.table(number);
        keep_table(&file, &path).map_err(kept)?;
        drop(file);
        State {
            table: number,
            on,
            given: state,
            seen,
        }
        .write(&self.folder)
        .map_err(kept)?;
        self.remove_others(number);
        let table = open_table(&path).map_err(kept)?;
        table.ok_or_else(|| format!("{} is not whole", path.display()))
    }

    /// The numbers of the tables that are there.
    fn numbers(&self) -> impl Iterator<Item = u64> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        entries.filter_map(|entry| {
            let name = entry.file_name();
            name.to_string_lossy().strip_prefix(TABLE)?.parse().ok()
        })
    }

    /// Removes the tables that no guest uses any more. Windows refuses for one that is shown to somebody, and the next
    /// one who comes by here removes it.
    fn remove_others(&self, newest: u64) {
        // A guest's writes belong to the places of one of them.
        let Ok(pinned) = self.pinned() else {
            return;
        };
        let old = self
            .numbers()
            .filter(|one| *one != newest && Some(*one) != pinned);
        for number in old {
            if fs::remove_file(self.table(number)).is_ok() {
                let _ = fs::remove_dir_all(self.given(number));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::first::{DATA, MARKS, REST};
    use crate::given::{LOGS, SYSTEM};
    use dsw_nt::logged::steps;
    use dsw_nt::settings::{self, Settings};
    use dsw_volume::disk::BEFORE;
    use dsw_volume::SECTOR;
    use dsx_files::bytes::Bytes;

    /// Settings of our own, and a folder for them.
    struct Few;

    impl Source for Few {
        fn state(&self) -> Result<String, String> {
            Ok("few".to_owned())
        }

        fn given(&self, _: Says<'_>) -> Result<given::Given, String> {
            let system = dsw_nt::disk::for_a_start(&dsw_nt::made::system(), Default::default())?;
            let logs = LOGS.map(|log| (format!("{SYSTEM}{log}"), Vec::new()));
            Ok(given::Given {
                places: Vec::new(),
                files: [(SYSTEM.to_owned(), system)]
                    .into_iter()
                    .chain(logs)
                    .collect(),
            })
        }
    }

    #[test]
    fn w_fr8_the_disk_is_made_once_and_later_only_what_changed_is_looked_at() {
        let top = std::env::temp_dir().join(format!("dsw-disk-{}", std::process::id()));
        let system = top.join("system");
        for folder in FOLDERS {
            fs::create_dir_all(system.join(folder)).unwrap();
        }
        // The letters of this computer's own system, and one more file.
        let own = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let own = own.join("System32").join(letters::FILE);
        fs::copy(own, system.join("System32").join(letters::FILE)).unwrap();
        fs::create_dir(system.join("WinSxS/amd64_part_1_none_2")).unwrap();
        fs::write(system.join("WinSxS/amd64_part_1_none_2/one.inf"), "one").unwrap();
        // What the installer wrote down beside the parts is this computer's.
        fs::write(system.join("WinSxS").join("poqexec.log"), "of here").unwrap();
        let new =
            |system: &Path, kept: &str| Disk::new(system.to_owned(), top.join(kept), Box::new(Few));
        let disk = new(&system, "kept");
        let quiet: Says<'_> = &|_| {};
        assert_eq!(disk.ready(quiet), Ok(true));
        let names = |volume: &Volume<Held>| -> Vec<String> {
            let all = 0..volume.table.count();
            all.map(|which| volume.table.path(which)).collect()
        };
        let first = disk.open(quiet).unwrap();
        assert!(names(&first).contains(&r"Windows\WinSxS\amd64_part_1_none_2\one.inf".to_owned()));
        assert!(!names(&first).iter().any(|name| name.contains("poqexec")));
        let has_journal = State::read(&disk.folder).unwrap().seen.is_some();
        assert_eq!(disk.ready(quiet), Ok(!has_journal));
        fs::write(system.join("WinSxS/amd64_part_1_none_2/two.inf"), "two").unwrap();
        // A guest still has the first one.
        let second = disk.open(quiet).unwrap();
        assert!(names(&second).contains(&r"Windows\WinSxS\amd64_part_1_none_2\two.inf".to_owned()));
        assert!(!names(&first).contains(&r"Windows\WinSxS\amd64_part_1_none_2\two.inf".to_owned()));
        // Without a journal that goes back so far, the times of the folders say it.
        let mut state = State::read(&disk.folder).unwrap();
        state.seen = None;
        state.write(&disk.folder).unwrap();
        fs::remove_file(system.join("WinSxS/amd64_part_1_none_2/one.inf")).unwrap();
        let third = disk.open(quiet).unwrap();
        assert!(!names(&third).contains(&r"Windows\WinSxS\amd64_part_1_none_2\one.inf".to_owned()));
        // Whoever starts goes on meanwhile, and hears of what is wrong when it reads.
        let coming = new(&system, "kept").begin(|_| {});
        let mut boot = [0; 512];
        coming.read(0, &mut boot).unwrap();
        assert_eq!(&boot[3..7], b"NTFS");
        let none = new(&top.join("none"), "other").begin(|_| {});
        assert!(none.read(0, &mut boot).is_err() && none.volume().is_err());
        drop(coming);
        // What a guest writes is there the next time, also when this computer's system has changed meanwhile, and nobody
        // else has the disk as long as the guest does.
        use dsw_nt::disk::Disk as _;
        let first = || new(&system, "kept").first(|_| {});
        let guest = first().unwrap();
        let at = guest.len() / 2 / 4096 * 4096;
        guest.write(at, &[7; 4096]).unwrap();
        assert!(first().err().unwrap().contains("already running"));
        guest.keep().unwrap();
        let state = guest.state().unwrap();
        // Its settings are those on its disk. One that ended between two of them has them whole the next time.
        let first_settings = guest.settings().unwrap().unwrap();
        let place = guest.place(SYSTEM).unwrap().unwrap();
        let (begins, ..) = place.parts(1)[0];
        let mut half = first_settings.clone();
        half[4..8].copy_from_slice(&9u32.to_le_bytes());
        half[8..12].copy_from_slice(&8u32.to_le_bytes());
        dsw_nt::settings::seal(&mut half);
        let begins = BEFORE * SECTOR + begins.unwrap();
        guest.write(begins, &half[..4096]).unwrap();
        let again = guest.settings().unwrap().unwrap();
        assert_eq!(again[4096..], first_settings[4096..]);
        assert_eq!(again[4..12], [8, 0, 0, 0, 8, 0, 0, 0]);
        let mut now = vec![0; 4096];
        guest.read(begins, &mut now).unwrap();
        assert_eq!(now, again[..4096]);
        // One whose log has more of them than their file has room for: the rest is beside the disk, and is there again
        // when the guest's own logs are gone.
        let mut longer = Settings::default();
        longer.key("New").set("Long", 3, vec![1; 9000]);
        let longer = settings::with(&again, &longer).unwrap();
        assert!(longer.len() as u64 > place.room());
        let number = 8;
        let step = steps(&again, &longer, place.room()).unwrap();
        for step in step {
            guest.keep_settings(&place, step).unwrap();
        }
        for _ in 0..2 {
            assert_eq!(guest.settings().unwrap().unwrap(), longer);
            let rests = guest.rests().unwrap();
            assert_eq!(rests.len(), 1);
            assert!(rests[0].0.ends_with(format!("{REST}{number}")));
        }
        // What cannot be made whole is told of, and stays as it is.
        let mut wrong = longer[..4096].to_vec();
        wrong[4..8].copy_from_slice(&9u32.to_le_bytes());
        settings::seal(&mut wrong);
        guest.write(begins, &wrong).unwrap();
        for (path, _) in guest.rests().unwrap() {
            fs::remove_file(path).unwrap();
        }
        let why = guest.settings().unwrap().unwrap_err();
        assert!(why.contains("cannot be made whole"), "{why}");
        guest.read(begins, &mut now).unwrap();
        assert_eq!(now, wrong);
        drop(guest);
        fs::write(system.join("WinSxS/amd64_part_1_none_2/three.inf"), "three").unwrap();
        assert_eq!(disk.ready(quiet), Ok(true));
        let guest = first().unwrap();
        assert_eq!(guest.state().unwrap(), state);
        let mut read = [0; 512];
        guest.read(at, &mut read).unwrap();
        assert_eq!(read, [7; 512]);
        drop(guest);
        for name in [DATA, MARKS] {
            fs::remove_file(disk.folder.join(name)).unwrap();
        }
        // A table that is cut off is made again.
        drop((first, second, third));
        let number = State::read(&disk.folder).unwrap().table;
        fs::write(disk.table(number), "dswdisk1").unwrap();
        assert_eq!(disk.ready(quiet), Ok(true));
        fs::remove_dir_all(top).unwrap();
    }
}
