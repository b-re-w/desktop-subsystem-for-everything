//! The guest's disk while a guest has it: the volume, which gets ready meanwhile, and what the guest wrote to it. Where the
//! volume's files come from is for whoever made it: this computer's own system (`disk`), or an image ([`crate::from_image`]).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Instant, UNIX_EPOCH};

use dsw_nt::logged::{steps, whole, Rest, Step};
use dsw_nt::whole::check;
use dsw_volume::disk::{sectors_of_volume, BEFORE};
use dsw_volume::file::{Kept, Place};
use dsw_volume::letters;
use dsw_volume::table::{Form, Table};
use dsw_volume::tree::{Contents, Tree};
use dsw_volume::volume::Volume;
use dsw_volume::written::{belongs_to, Written};
use dsw_volume::{CLUSTER, SECTOR};
use dsx_files::bytes::Bytes;
use dsx_memory::ShownFile;

use crate::given::{LOGS, SYSTEM};
use crate::zone;

#[cfg(windows)]
#[path = "first.mingw.rs"]
mod host;
#[cfg(unix)]
#[path = "first.posix.rs"]
mod host;

/// What the guest wrote, and which clusters of the disk that is.
pub(crate) const DATA: &str = "written";
pub(crate) const MARKS: &str = "written.marks";
/// The end of the settings where their file has no room for it yet, with the number from which on it counts.
pub(crate) const REST: &str = "settings-rest-";

/// Whoever is told what goes on, a line at a time.
pub type Says<'a> = &'a (dyn Fn(&str) + Sync);

/// The volume, and which state of the system it is.
pub(crate) type Found<C> = Result<(Volume<C>, u64), String>;

/// The disk of a guest that starts meanwhile. Whoever reads it first waits until it is ready.
///
/// A guest is given nothing of a disk that is not looked at yet, not even of a folder that is: a file may have a name in
/// another one, and what is in use on the disk is told by all of them together.
pub struct Coming<C> {
    thread: Mutex<Option<JoinHandle<Found<C>>>>,
    volume: OnceLock<Found<C>>,
}

impl<C: Contents + 'static> Coming<C> {
    /// What `finds` comes to, by another thread. `says` is told how long it took.
    pub(crate) fn new(
        says: impl Fn(&str) + Send + Sync + 'static,
        finds: impl FnOnce(Says<'_>) -> Found<C> + Send + 'static,
    ) -> Coming<C> {
        let thread = std::thread::spawn(move || {
            let begun = Instant::now();
            let volume = finds(&says);
            says(&format!("ready after {:?}", begun.elapsed()));
            volume
        });
        Coming {
            thread: Mutex::new(Some(thread)),
            volume: OnceLock::new(),
        }
    }

    /// The volume, once it is ready.
    pub fn volume(&self) -> Result<&Volume<C>, String> {
        self.found().map(|(volume, _)| volume)
    }

    fn found(&self) -> Result<&(Volume<C>, u64), String> {
        let volume = self.volume.get_or_init(|| {
            let thread = self
                .thread
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            let done = thread.map(JoinHandle::join);
            match done {
                Some(Ok(volume)) => volume,
                _ => Err("looking at the disk broke off".to_owned()),
            }
        });
        volume.as_ref().map_err(Clone::clone)
    }
}

impl<C: Contents + 'static> Bytes for Coming<C> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        self.volume().map_err(io::Error::other)?.read(at, into)
    }
}

/// The whole disk, with the volume as its one partition, and what the guest wrote to it.
pub struct First<C> {
    disk: Written<dsw_volume::disk::Disk<Coming<C>>>,
    len: u64,
    folder: PathBuf,
}

impl<C: Contents + 'static> First<C> {
    /// The disk in `folder`, whose volume is `coming` and as `known` says: how many sectors it has, and its number. Where
    /// nothing is known of it, this waits for it. `data` and `marks` are what the guest wrote, which nobody else has now.
    pub(crate) fn open(
        folder: PathBuf,
        coming: Coming<C>,
        known: Option<(u64, u64)>,
        (data, marks): (File, File),
    ) -> Result<First<C>, String> {
        let (sectors, serial) = match known {
            Some(known) => known,
            None => {
                let table = &coming.volume()?.table;
                (table.sectors(), table.serial())
            }
        };
        let id = |of: &[u8; 8]| -> [u8; 16] {
            let [low, high] = [*of, serial.to_le_bytes()];
            std::array::from_fn(|at| if at < 8 { low[at] } else { high[at - 8] })
        };
        let disk = dsw_volume::disk::Disk::new(coming, sectors, id(b"DSW disk"), id(b"DSW part"));
        let len = disk.len();
        let start =
            host::host_start().map_err(|why| format!("when this computer was started: {why}"))?;
        let disk = Written::open(disk, len, data, marks, start);
        let disk =
            disk.map_err(|why| format!("what the guest wrote, in {}: {why}", folder.display()))?;
        Ok(First { disk, len, folder })
    }

    fn made_of(&self) -> &dsw_volume::disk::Disk<Coming<C>> {
        self.disk.base()
    }

    /// The number of the state of the system that the disk's places are of.
    pub(crate) fn state(&self) -> io::Result<u64> {
        let found = self.made_of().volume().found();
        found.map(|(_, state)| *state).map_err(io::Error::other)
    }
}

/// The volume as the guest left it.
struct AsLeft<'a, C>(&'a First<C>);

impl<C: Contents + 'static> Bytes for AsLeft<'_, C> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        self.0.disk.read(BEFORE * SECTOR + at, into)
    }
}

impl<C: Contents + 'static> First<C> {
    pub(crate) fn place(&self, path: &str) -> io::Result<Option<Place>> {
        let volume = self.made_of().volume().volume().map_err(io::Error::other)?;
        let Some(which) = volume.table.find(path) else {
            return Ok(None);
        };
        let (at, sequence) = volume.table.record_of(which);
        Place::read(&AsLeft(self), at, sequence)
    }

    /// All files that the disk has now.
    pub fn files(&self) -> io::Result<Vec<Kept>> {
        dsw_volume::file::all(&AsLeft(self))
    }

    /// What the file `one` holds.
    pub fn take(&self, one: &Kept) -> io::Result<Vec<u8>> {
        let left = AsLeft(self);
        let place = Place::read(&left, one.at, one.sequence)?;
        place.map_or(Ok(Vec::new()), |place| place.bytes(&left))
    }

    /// The settings of the system as the guest left them, with the time zone that this computer has now. Where it ended
    /// without a word they are made whole. All of it is on the disk, or beside it, before anybody has them.
    fn read_settings(&self) -> Result<Vec<u8>, String> {
        let failed = |why: io::Error| why.to_string();
        let place = self.place(SYSTEM).map_err(failed)?;
        let place = place.ok_or_else(|| format!("the disk has no {SYSTEM}"))?;
        let left = AsLeft(self);
        let file = place.bytes(&left).map_err(failed)?;
        let logs = LOGS.map(|log| {
            let log = self.place(&format!("{SYSTEM}{log}"))?;
            log.map_or(Ok(Vec::new()), |log| log.bytes(&left))
        });
        let [one, other] = logs;
        let logs = [one.map_err(failed)?, other.map_err(failed)?];
        let rests = self.rests().map_err(failed)?;
        let read = rests.iter().filter_map(|(_, rest)| rest.clone());
        let read: Vec<Rest> = read.collect();
        let made = whole(&file, [&logs[0], &logs[1]], &read)?;
        let is_made = made.is_some();
        let mut settings = made.unwrap_or_else(|| file.clone());
        match zone::now().map(|zone| zone.changes(&settings)) {
            // The guest has another one then, and starts all the same.
            Some(Err(why)) => eprintln!("the guest's time zone is not this computer's: {why}"),
            Some(Ok(changes)) => {
                for (from, bytes) in changes {
                    settings[from..][..bytes.len()].copy_from_slice(&bytes);
                }
            }
            None => {}
        }
        match check(&settings) {
            // The kernel would stop with no more than a number, and use the logs again before that.
            Err(why) if is_made => {
                return Err(format!(
                    "the guest ended without a word, and its settings cannot be made whole: {why}. Nothing on its disk was changed"
                ))
            }
            // The guest wrote them to their end so. The kernel takes some of what it did, and nobody else can say.
            Err(why) => eprintln!("the guest's settings are not as they should be: {why}"),
            Ok(()) => {}
        }
        for step in steps(&file, &settings, place.room())? {
            self.keep_settings(&place, step).map_err(failed)?;
        }
        Ok(settings)
    }

    /// Does one step of what keeps the settings, whose file is at `place`.
    pub(crate) fn keep_settings(&self, place: &Place, step: Step) -> io::Result<()> {
        match step {
            Step::Rest(number, bytes) => {
                let path = self.folder.join(format!("{REST}{number}"));
                let fresh = path.with_extension("new");
                let mut file = File::create(&fresh)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                fs::rename(&fresh, &path)
            }
            Step::Write(at, bytes) => self.change(place, at as u64, &bytes, self.state()?),
            Step::Keep => self.disk.keep(),
            Step::Only(kept) => {
                let kept = kept.map(|number| self.folder.join(format!("{REST}{number}")));
                for (path, _) in self.rests()? {
                    if Some(&path) != kept.as_ref() {
                        fs::remove_file(path)?;
                    }
                }
                Ok(())
            }
        }
    }

    /// What is kept beside the disk of settings that had no room in their file. One without a rest is of a start that
    /// broke off.
    pub(crate) fn rests(&self) -> io::Result<Vec<(PathBuf, Option<Rest>)>> {
        let mut all = Vec::new();
        for one in fs::read_dir(&self.folder)? {
            let one = one?;
            if one.file_name().to_string_lossy().starts_with(REST) {
                let is_new = one.path().extension().is_some();
                let read = if is_new {
                    Vec::new()
                } else {
                    fs::read(one.path())?
                };
                all.push((one.path(), Rest::read(&read)));
            }
        }
        Ok(all)
    }

    /// Writes `bytes` over what the file at `place` has from `from` on.
    fn change(&self, place: &Place, from: u64, bytes: &[u8], state: u64) -> io::Result<()> {
        let end = from + bytes.len() as u64;
        for (at, begins, len) in place.parts(end) {
            let (first, last) = (from.max(begins), end.min(begins + len));
            if first >= last {
                continue;
            }
            let at = at.ok_or(io::ErrorKind::Unsupported)?;
            let part = &bytes[(first - from) as usize..(last - from) as usize];
            let at = BEFORE * SECTOR + at + (first - begins);
            self.disk.write(at, part, state)?;
        }
        Ok(())
    }
}

impl<C: Contents + 'static> dsw_nt::disk::Disk for First<C> {
    fn len(&self) -> u64 {
        self.len
    }

    fn id(&self) -> [u8; 16] {
        self.made_of().id
    }

    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        self.disk.read(at, into)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> io::Result<()> {
        self.disk.write(at, bytes, self.state()?)
    }

    fn keep(&self) -> io::Result<()> {
        self.disk.keep()
    }

    fn forget(&self, at: u64, len: u64) -> io::Result<()> {
        self.disk.forget(at, len, self.state()?)
    }

    fn settings(&self) -> Option<Result<Vec<u8>, String>> {
        Some(self.read_settings())
    }

    fn tells(&self, at: u64) -> String {
        let first = BEFORE * SECTOR;
        match (at.checked_sub(first), self.made_of().volume().volume()) {
            (Some(at), Ok(volume)) if at < volume.len() => volume.tells(at),
            _ => "the list of partitions".to_owned(),
        }
    }
}

pub(crate) fn open_table(path: &Path) -> io::Result<Option<Table>> {
    let file = match File::open(path) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    if file.metadata()?.len() == 0 {
        return Ok(None);
    }
    // SAFETY: a table is written under another name, and never again once it has this one. Windows refuses to shorten a
    // file that is shown.
    let shown = unsafe { ShownFile::of(&file)? };
    Ok(Table::open(Arc::new(shown)))
}

/// Writes `file`, a table, to `path` by way of a fresh one beside it. All of it is on the disk before anything names it.
pub(crate) fn keep_table(file: &[u8], path: &Path) -> io::Result<()> {
    let fresh = path.with_file_name("new");
    let mut into = File::create(&fresh)?;
    into.write_all(file)?;
    into.sync_all()?;
    drop(into);
    fs::rename(&fresh, path)
}

/// The state that the writes of a guest in `folder` are of, if one ever wrote.
pub(crate) fn pinned(folder: &Path) -> io::Result<Option<u64>> {
    match File::open(folder.join(MARKS)) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
        marks => belongs_to(&marks?),
    }
}

/// What the guest in `folder` wrote: nobody else has these two as long as they are open.
pub(crate) fn written_by_guest(folder: &Path) -> Result<(File, File), String> {
    let open = |name: &str| host::alone(&folder.join(name)).map_err(|why| not_open(folder, &why));
    Ok((open(DATA)?, open(MARKS)?))
}

/// What to say when a file in `folder` is not opened: another guest may have the disk.
pub(crate) fn not_open(folder: &Path, why: &io::Error) -> String {
    match host::is_in_use(why) {
        true => "the guest's disk is in use: DSW is already running".to_owned(),
        false => format!("keeping the disk in {}: {why}", folder.display()),
    }
}

/// A volume for `tree` as large as its files and what is free on the host's disk, where `folder` has what the guest writes:
/// what the guest sees as free is what there is. NTFS reads what says which parts are in use when it begins, so a larger one
/// costs something at each start. `large` is the system's file of large letters.
pub(crate) fn form(tree: &Tree, folder: &Path, large: Option<Vec<u8>>) -> Result<Form, String> {
    /// What NTFS keeps of each file, twice for those that come, and what it has beside that.
    const EACH: u64 = 4096;
    const BESIDE: u64 = 1 << 30;
    let large = large.and_then(|file| letters::large(&file));
    let room = host::room_on_disk(folder);
    let room = room.map_err(|why| format!("the disk of {}: {why}", folder.display()))?;
    let files = tree.nodes.iter();
    let files: u64 = files
        .map(|one| one.len.next_multiple_of(CLUSTER) + EACH)
        .sum();
    let len = (files + BESIDE + room).next_multiple_of(1 << 20);
    let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH);
    Ok(Form {
        sectors: sectors_of_volume(len).ok_or("the disk is too small")?,
        before: BEFORE,
        // Two volumes are not to have the same.
        serial: now.unwrap_or_default().as_nanos() as u64,
        name: "Windows".to_owned(),
        letters: large.ok_or_else(|| format!("the system has no {}", letters::FILE))?,
        made: tree.nodes[0].times.made,
    })
}
