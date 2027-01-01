//! Somebody else's disk, which a program beside the container has open and lends the kernel's process: the
//! file of an image, or a device ([`super::Offered::lend_disk`]).
//!
//! Only the open file goes to that process. It can open neither the file nor the device, and has no other
//! right to it than to read, and to write when the disk is to be written.
//!
//! A disk that is only seen ([`SeenDisk`]) is open nowhere yet. The kernel's process has its table, which needs no
//! right, and asks for the rest as soon as the guest reads any of it. Who shows the disk asks its user then,
//! who may take their time, and the guest's program waits for the answer.

use std::fs::File;
use std::io::{self, ErrorKind};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use super::coming::{News, PieceNews};
use super::host::{self, Holes};
use super::{errno, number_of, About, Errno, Opened, Opener, FILE};
use crate::disk_image::{DiskImage, Place, SECTOR};
use crate::disk_table::{self, Table};

/// Where it is in the folder that it is lent by.
const PATH: &str = "/disk";
/// Where the whole of one is that is only seen. Who opens it waits for its user.
pub(super) const CONTENT: &str = "/content";

/// A disk that this program has open.
#[derive(Debug)]
pub struct LentDisk {
    file: File,
    about: About,
    /// The sectors of a device, or 0.
    sector: u64,
    written: bool,
}

impl LentDisk {
    /// The disk in the open file `file`. One that is written has what its last writer left undone finished
    /// here, so that whoever asked for the disk hears it when it cannot be used.
    pub fn file(file: File, written: bool) -> io::Result<LentDisk> {
        let about = host::about(&file)?;
        if about.kind != FILE {
            return Err(ErrorKind::IsADirectory.into());
        }
        let lent = LentDisk {
            file,
            about,
            sector: 0,
            written,
        };
        DiskImage::of_file(Box::new(lent.place()?), written)?;
        Ok(LentDisk {
            about: host::about(&lent.file)?,
            ..lent
        })
    }

    /// The device `file`, a disk of `size` bytes in sectors of `sector`.
    pub fn device(file: File, size: u64, sector: u64, written: bool) -> io::Result<LentDisk> {
        let about = About {
            size,
            kind: FILE,
            links: 1,
            read_only: (!written).into(),
            ..About::default()
        };
        let lent = LentDisk {
            file,
            about,
            sector,
            written,
        };
        DiskImage::of_device(Box::new(lent.place()?), sector, written)?;
        Ok(lent)
    }

    /// Whether the guest may write it.
    pub fn is_written(&self) -> bool {
        self.written
    }

    fn place(&self) -> io::Result<HostPlace> {
        Ok(HostPlace::new(
            self.file.try_clone()?,
            self.sector,
            self.about.size,
        ))
    }

    pub(super) fn open(&self, path: &str) -> Result<Opened, Errno> {
        if path != PATH {
            return Err(errno::ENOENT);
        }
        self.opened()
    }

    pub(super) fn opened(&self) -> Result<Opened, Errno> {
        Ok(Opened {
            file: Some(self.file.try_clone().map_err(number_of)?),
            drive: 0,
            about: self.about,
            sector: self.sector,
            seen: None,
        })
    }
}

/// Opens a disk that is only seen, and returns once its user answered.
type Content = Arc<dyn Fn() -> io::Result<LentDisk> + Send + Sync>;

/// A disk that the guest sees with its partitions, and that nobody opened yet. It is only read.
pub struct SeenDisk {
    about: About,
    sector: u64,
    table: Vec<u8>,
    content: Content,
}

impl SeenDisk {
    /// The disk that the host tells `about`. `content` opens it, each time that a guest's kernel asks for what
    /// is on it. It is called on a thread that nothing else waits for.
    pub fn of(
        about: &disk_table::About,
        content: impl Fn() -> io::Result<LentDisk> + Send + Sync + 'static,
    ) -> io::Result<SeenDisk> {
        let table = Table::of(about);
        let table = table.map_err(|why| io::Error::new(ErrorKind::InvalidData, why))?;
        Ok(SeenDisk {
            about: About {
                size: about.size,
                kind: FILE,
                links: 1,
                read_only: 1,
                ..About::default()
            },
            sector: about.sector,
            table: table.bytes(),
            content: Arc::new(content),
        })
    }

    pub(super) fn open(&self, path: &str) -> Result<Opened, Errno> {
        if path != PATH {
            return Err(errno::ENOENT);
        }
        Ok(Opened {
            file: None,
            drive: 0,
            about: self.about,
            sector: self.sector,
            seen: Some(self.table.clone()),
        })
    }

    pub(super) fn content(&self) -> Content {
        Arc::clone(&self.content)
    }
}

/// A disk as the kernel's process has it.
pub(super) enum Disk {
    Image(DiskImage),
    Seen(Arc<Seen>),
}

impl Disk {
    /// The disk in what was opened, which is the disk's alone from here on. Of one that is only seen `opener` gives
    /// the rest later, and `news` is told when it did.
    pub(super) fn of(
        opened: &mut Opened,
        writable: bool,
        opener: Arc<dyn Opener>,
        news: News,
    ) -> Result<Disk, Errno> {
        let Some(table) = opened.seen.take() else {
            return Ok(Disk::Image(image(opened, writable)?));
        };
        if writable {
            return Err(errno::EROFS);
        }
        let (size, sector) = (opened.about.size, opened.sector);
        if !(SECTOR..=disk_table::PAGE).contains(&sector) || !sector.is_power_of_two() {
            return Err(errno::EINVAL);
        }
        Ok(Disk::Seen(Arc::new(Seen {
            table: Table::parse(&table).ok_or(errno::EIO)?,
            size: size - size % sector,
            sector,
            opener,
            news,
            answer: Mutex::new(Answer::NotAsked),
            content: OnceLock::new(),
        })))
    }

    pub(super) fn size(&self) -> u64 {
        match self {
            Disk::Image(disk) => disk.size(),
            Disk::Seen(disk) => disk.size,
        }
    }

    pub(super) fn sector(&self) -> u64 {
        match self {
            Disk::Image(disk) => disk.sector(),
            Disk::Seen(disk) => disk.sector,
        }
    }

    pub(super) fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        match self {
            Disk::Image(disk) => disk.read(at, into),
            Disk::Seen(disk) => disk.read(at, into),
        }
    }

    pub(super) fn write(&self, at: u64, bytes: &[u8]) -> io::Result<()> {
        match self {
            Disk::Image(disk) => disk.write(at, bytes),
            Disk::Seen(_) => Err(ErrorKind::ReadOnlyFilesystem.into()),
        }
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        match self {
            Disk::Image(disk) => disk.sync(),
            // Nothing is written to it.
            Disk::Seen(_) => Ok(()),
        }
    }
}

/// What became of the question for what a disk holds.
enum Answer {
    NotAsked,
    Waits,
    /// Nobody is asked again as long as the disk is there.
    Refused(Errno),
}

/// A disk that is only seen, in the kernel's process.
pub(super) struct Seen {
    table: Table,
    size: u64,
    sector: u64,
    opener: Arc<dyn Opener>,
    news: News,
    answer: Mutex<Answer>,
    /// The disk itself, once its user let the guest read it.
    content: OnceLock<DiskImage>,
}

impl Seen {
    fn answer(&self) -> MutexGuard<'_, Answer> {
        self.answer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether these bytes can be read now: `Some`, or `None` when the disk is asked for. With `looks` it is not
    /// asked for. An error when it was not given.
    pub(super) fn ready(
        self: &Arc<Self>,
        at: u64,
        length: u64,
        looks: bool,
    ) -> Result<Option<u64>, Errno> {
        if self.content.get().is_some() || self.table.has(at, length) {
            return Ok(Some(0));
        }
        let mut answer = self.answer();
        match *answer {
            // It came just now.
            _ if self.content.get().is_some() => return Ok(Some(0)),
            Answer::Refused(why) => return Err(why),
            Answer::NotAsked if !looks => {}
            Answer::NotAsked | Answer::Waits => return Ok(None),
        }
        let asks = Arc::clone(self);
        let asking = std::thread::Builder::new().name("a seen disk".into());
        asking.spawn(move || asks.ask()).map_err(number_of)?;
        *answer = Answer::Waits;
        Ok(None)
    }

    /// Asks for the disk, and tells the kernel once there is an answer.
    fn ask(&self) {
        let opened = self.opener.open(CONTENT, host::For::Reading);
        let came = opened.and_then(|mut opened| {
            // Another disk may have taken its place since.
            if opened.about.size / self.sector != self.size / self.sector {
                return Err(errno::EIO);
            }
            image(&mut opened, false)
        });
        {
            let mut answer = self.answer();
            match came {
                Ok(disk) => drop(self.content.set(disk)),
                Err(why) => *answer = Answer::Refused(why),
            }
        }
        if let Some(tell) = self.news.get() {
            tell(PieceNews::Came);
        }
    }

    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        match self.content.get() {
            Some(disk) => disk.read(at, into),
            None if self.table.read(at, into) => Ok(()),
            None => Err(ErrorKind::PermissionDenied.into()),
        }
    }
}

/// The disk in what was opened, which is the disk's alone from here on.
fn image(opened: &mut Opened, writable: bool) -> Result<DiskImage, Errno> {
    let file = opened.file.take().ok_or(errno::EINVAL)?;
    let sector = opened.sector;
    let place = Box::new(HostPlace::new(file, sector, opened.about.size));
    let disk = match sector {
        0 => DiskImage::of_file(place, writable),
        sector => DiskImage::of_device(place, sector, writable),
    };
    disk.map_err(|why| {
        eprintln!("a disk is not opened: {why}");
        number_of(why)
    })
}

/// The open file, for a disk's bytes. It may be open past the host's cache, which takes whole sectors alone,
/// from memory that begins at one.
struct HostPlace {
    file: File,
    holes: Holes,
    /// The sectors of a device, or 0, and how many bytes it has.
    device: u64,
    size: u64,
}

#[derive(Clone, Copy)]
#[repr(align(4096))]
struct Page(#[expect(dead_code, reason = "read as plain bytes")] [u8; 4096]);

/// The most bytes that go through memory of this program's own at once, in pages.
const AT_ONCE: usize = 16;

impl HostPlace {
    fn new(file: File, device: u64, size: u64) -> HostPlace {
        HostPlace {
            file,
            holes: Holes::of(false, false),
            device,
            size,
        }
    }

    fn takes(&self, memory: *const u8) -> bool {
        memory as u64 % self.device.max(SECTOR) == 0
    }

    /// Has `run` do for each part of `len` bytes what it does with memory that begins at a page.
    fn in_parts(
        len: usize,
        mut run: impl FnMut(std::ops::Range<usize>, &mut [u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut pages = vec![Page([0; 4096]); len.div_ceil(4096).min(AT_ONCE)];
        let room = size_of_val(&pages[..]);
        // SAFETY: the pages are plain bytes, one after the other, and are used by nobody else here.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(pages.as_mut_ptr().cast::<u8>(), room) };
        let mut at = 0;
        while at < len {
            let some = (len - at).min(room);
            run(at..at + some, &mut bytes[..some])?;
            at += some;
        }
        Ok(())
    }

    fn read_all(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let mut done = 0;
        while done < into.len() {
            match host::read_at(&self.file, at + done as u64, &mut into[done..]) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(read) => done += read,
                Err(why) if why.kind() == ErrorKind::Interrupted => {}
                Err(why) => return Err(why),
            }
        }
        Ok(())
    }

    fn write_all(&self, at: u64, bytes: &[u8]) -> io::Result<()> {
        let mut done = 0;
        while done < bytes.len() {
            match host::write_at(&self.file, &self.holes, at + done as u64, &bytes[done..]) {
                Ok(0) => return Err(ErrorKind::StorageFull.into()),
                Ok(written) => done += written,
                Err(why) if why.kind() == ErrorKind::Interrupted => {}
                Err(why) => return Err(why),
            }
        }
        Ok(())
    }
}

impl Place for HostPlace {
    fn length(&self) -> io::Result<u64> {
        match self.device {
            0 => Ok(self.file.metadata()?.len()),
            _ => Ok(self.size),
        }
    }

    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        if self.takes(into.as_ptr()) {
            return self.read_all(at, into);
        }
        Self::in_parts(into.len(), |part, memory| {
            self.read_all(at + part.start as u64, memory)?;
            into[part].copy_from_slice(memory);
            Ok(())
        })
    }

    fn write(&self, at: u64, bytes: &[u8]) -> io::Result<()> {
        if self.takes(bytes.as_ptr()) {
            return self.write_all(at, bytes);
        }
        Self::in_parts(bytes.len(), |part, memory| {
            memory.copy_from_slice(&bytes[part.clone()]);
            self.write_all(at + part.start as u64, memory)
        })
    }

    fn set_length(&self, len: u64) -> io::Result<()> {
        self.file.set_len(len)
    }

    fn sync(&self) -> io::Result<()> {
        match self.device {
            0 => host::sync(&self.file),
            _ => host::sync_device(&self.file),
        }
    }
}
