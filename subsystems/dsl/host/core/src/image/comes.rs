//! The disk of a system that is not made: any part of it is made of the publisher's squashfs as it is asked
//! for. It is byte for byte the disk that an install writes of the same image ([`super::squashfs::read`]).
//!
//! The names, the owners and the places of all files are in the squashfs' tables, which are less than a
//! hundredth of it and are read first. With them it is known which block of the image has each byte of the disk
//! ([`Layout`]).

use std::collections::BTreeMap;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dsx_files::bytes::{length_of, Bytes, Taker};
use dsx_files::features::Places;
use dsx_files::pieces::Sum;

use super::erofs::{Later, Writer};
use super::layout::{overlay, Layout};
use super::squashfs::{self, Contents};
use super::wrong;

/// What a file's data begins at a multiple of.
pub(super) const BLOCK: u64 = 4096;
/// The most bytes of the disk that are made at once, as they are in memory meanwhile.
const AT_ONCE: u64 = 64 << 20;

/// Notes how long `unpack` took.
pub(super) fn unpacked<T>(unpack: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let done = unpack();
    UNPACKED.fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
    done
}

/// How long this program took so far to unpack blocks, in nanoseconds.
static UNPACKED: AtomicU64 = AtomicU64::new(0);
/// The same, to lay disks out.
static LAID: AtomicU64 = AtomicU64::new(0);

pub(crate) fn unpack_took() -> Duration {
    Duration::from_nanos(UNPACKED.load(Ordering::Relaxed))
}

pub(crate) fn lay_took() -> Duration {
    Duration::from_nanos(LAID.load(Ordering::Relaxed))
}

/// An image, some parts of which are here already.
pub struct Ahead {
    from: Arc<dyn Bytes>,
    /// By where each begins in the image.
    parts: BTreeMap<u64, Vec<u8>>,
}

impl Ahead {
    /// How long the beginning is that says where the rest is.
    pub const BEGINNING: usize = 96;

    /// Gets what a disk is laid out by of the squashfs in `from`: its beginning and its tables.
    pub fn of(from: Arc<dyn Bytes>) -> io::Result<Self> {
        let beginning = from.take(0, Self::BEGINNING)?;
        let tables = squashfs::tables(&beginning)?;
        let rest = from.take(tables.start, length_of(&tables)?)?;
        Ok(Self::with(from, beginning, tables.start, rest))
    }

    /// The same, where that was kept from before.
    pub fn with(from: Arc<dyn Bytes>, beginning: Vec<u8>, tables_at: u64, tables: Vec<u8>) -> Self {
        let parts = [(0, beginning), (tables_at, tables)].into();
        Self { from, parts }
    }

    /// What to keep of it for [`Ahead::with`]: the beginning, and the tables with their place.
    pub fn parts(&self) -> impl Iterator<Item = (u64, &[u8])> {
        self.parts.iter().map(|(at, part)| (*at, part.as_slice()))
    }

    fn here(&self, at: u64, length: usize) -> Option<&[u8]> {
        let (from, part) = self.parts.range(..=at).next_back()?;
        let from = usize::try_from(at - from).ok()?;
        part.get(from..from.checked_add(length)?)
    }
}

impl Bytes for Ahead {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        match self.here(at, into.len()) {
            Some(here) => into.copy_from_slice(here),
            None => return self.from.read(at, into),
        }
        Ok(())
    }

    fn read_each(&self, wanted: &[Range<u64>], got: Taker<'_>) -> io::Result<()> {
        // Files' data, none of which is here.
        self.from.read_each(wanted, got)
    }
}

/// What a disk has but files' data, as it was written. The rest of it is zeros.
#[derive(Default)]
struct Written {
    at: u64,
    parts: Vec<(u64, Vec<u8>)>,
}

impl Write for Written {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.parts.last_mut() {
            Some((from, part)) if *from + part.len() as u64 == self.at => part.extend(bytes),
            _ => self.parts.push((self.at, bytes.to_vec())),
        }
        self.at += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Written {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(_) => None,
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// The names of a disk's files and all that is said of them, which are its last part, as they are written to `to`. Its
/// first block is kept, and nothing is between the two.
struct Names<W> {
    beginning: Vec<u8>,
    from: u64,
    at: u64,
    to: W,
}

impl<W: Write> Write for Names<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let end = self.at + bytes.len() as u64;
        if self.at >= self.from {
            self.to.write_all(bytes)?;
        } else if end <= BLOCK {
            self.beginning[self.at as usize..end as usize].copy_from_slice(bytes);
        } else {
            return Err(wrong("something is written between a disk's files"));
        }
        self.at = end;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

impl<W> Seek for Names<W> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(_) => None,
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// Lays out the disk of `image` with the files where `places` has them, for what is known by `source`: gives where each
/// file's data is, and writes the disk from there on to `names`, one part after the other.
pub fn lay_out(
    image: &Ahead,
    places: &Places,
    source: &Sum,
    names: &mut dyn Write,
) -> io::Result<Layout<Vec<u8>>> {
    let mut written = Names {
        beginning: vec![0; BLOCK as usize],
        from: places.end,
        at: 0,
        to: names,
    };
    let (contents, length, files) = laid(image, &mut written, Some(places), &mut |_, _| ())?;
    Layout::of(
        &contents,
        &files,
        &written.beginning,
        places.end,
        length,
        source,
    )
}

/// Writes all of the disk of `image` to `out` but the files' data, and gives where that is and how long the disk is.
fn laid<W: Write + Seek>(
    image: &Ahead,
    out: &mut W,
    places: Option<&Places>,
    named: squashfs::Named<'_>,
) -> io::Result<(Contents, u64, Vec<Later>)> {
    let began = Instant::now();
    let mut writer = Writer::new(out)?;
    let contents = squashfs::lay(image, &mut writer, named)?;
    let (length, files) = writer.lay(&mut |files| {
        let Some(places) = places else {
            return Ok(None);
        };
        for file in files {
            let block = places.blocks.get(file.file as usize);
            let block = block.ok_or_else(|| wrong("a file has no place on the disk"))?;
            file.at = u64::from(*block) * BLOCK;
        }
        Ok(Some(places.end))
    })?;
    LAID.fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
    Ok((contents, length, files))
}

/// How many of the first of `wanted` are made at once.
pub(crate) fn at_once(wanted: &[Range<u64>]) -> usize {
    let mut bytes = 0;
    let count = wanted.iter().take_while(|one| {
        let is_first = bytes == 0;
        bytes += one.end.saturating_sub(one.start);
        is_first || bytes <= AT_ONCE
    });
    count.count()
}

/// The disk of a squashfs, all of it in memory but the files' data: for who makes the list of its pieces.
pub struct Disk {
    image: Ahead,
    layout: Layout<Vec<u8>>,
    written: Written,
}

impl Disk {
    /// The disk with the files where `places` has them, or one after the other as an install writes them.
    pub fn of(image: Ahead, places: Option<&Places>) -> io::Result<Self> {
        Self::named(image, places, &mut |_, _| ()).map(|(disk, _, _)| disk)
    }

    /// The same, with where each file's data is, in the order of the disk, and how many files the image has, also empty
    /// ones. `named` hears each file's path, and its number or the path that it is another name of.
    pub(super) fn named(
        image: Ahead,
        places: Option<&Places>,
        named: squashfs::Named<'_>,
    ) -> io::Result<(Self, Vec<Later>, usize)> {
        let mut written = Written::default();
        let (contents, length, files) = laid(&image, &mut written, places, named)?;
        let names = match places {
            Some(places) => places.end,
            None => {
                (files.last()).map_or(BLOCK, |file| (file.at + file.size).next_multiple_of(BLOCK))
            }
        };
        let mut beginning = vec![0; BLOCK as usize];
        let start = 0..BLOCK;
        for (at, bytes) in &written.parts {
            overlay(&mut beginning, &start, *at, bytes);
        }
        let layout = Layout::of(&contents, &files, &beginning, names, length, &[0; 32])?;
        let disk = Self {
            image,
            layout,
            written,
        };
        Ok((disk, files, contents.files.len()))
    }

    /// How long the disk is.
    pub fn length(&self) -> u64 {
        self.layout.length()
    }

    /// All of it from the start on, for who makes the list of its pieces.
    pub fn whole(&self) -> impl Read + '_ {
        Whole {
            disk: self,
            at: 0,
            now: io::Cursor::new(Vec::new()),
        }
    }
}

impl Bytes for Disk {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let end = at.checked_add(into.len() as u64);
        let wanted = at..end.ok_or(io::ErrorKind::UnexpectedEof)?;
        self.read_each(&[wanted], &mut |_, bytes| {
            into.copy_from_slice(&bytes);
            Ok(())
        })
    }

    fn read_each(&self, wanted: &[Range<u64>], got: Taker<'_>) -> io::Result<()> {
        let mut done = 0;
        while done < wanted.len() {
            let rest = &wanted[done..];
            let rest = &rest[..at_once(rest)];
            let mut plan = self.layout.plan(rest)?;
            for (part, one) in plan.parts().iter_mut().zip(rest) {
                for (at, bytes) in &self.written.parts {
                    overlay(part, one, *at, bytes);
                }
            }
            plan.get(&self.image, done, got)?;
            done += rest.len();
        }
        Ok(())
    }

    fn along(&self, part: Range<u64>) -> io::Result<Vec<Range<u64>>> {
        Ok(self.layout.along(part))
    }
}

struct Whole<'a> {
    disk: &'a Disk,
    at: u64,
    now: io::Cursor<Vec<u8>>,
}

impl Read for Whole<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.now.position() == self.now.get_ref().len() as u64 {
            let end = self.disk.length().min(self.at + AT_ONCE);
            let next = self.at..end;
            self.now = io::Cursor::new(self.disk.take(self.at, length_of(&next)?)?);
            self.at = end;
        }
        self.now.read(into)
    }
}

#[cfg(test)]
mod tests {
    use super::super::squashfs::tests::{sample, sample_of};
    use super::*;
    use dsx_files::pieces::{self, Sums, PIECE};
    use std::sync::Mutex;

    /// The disk that an install writes.
    fn written(image: &Vec<u8>) -> Vec<u8> {
        let mut disk = io::Cursor::new(Vec::new());
        let mut writer = Writer::new(&mut disk).unwrap();
        squashfs::read(image, 0, &mut writer).unwrap();
        writer.finish().unwrap();
        disk.into_inner()
    }

    /// An image that says which parts were read, and ends early when it is told to.
    struct Asked(Vec<u8>, Mutex<Vec<Range<u64>>>, u64);

    impl Bytes for Asked {
        fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
            let end = at + into.len() as u64;
            if end > self.2 {
                return Err(io::ErrorKind::ConnectionReset.into());
            }
            self.1.lock().unwrap().push(at..end);
            self.0.read(at, into)
        }
    }

    #[test]
    fn x_fr36_a_disk_that_comes_is_the_one_an_install_writes() {
        for (image, _) in [sample(), sample_of(true)] {
            let whole = written(&image);
            let disk = Disk::of(Ahead::of(Arc::new(image)).unwrap(), None).unwrap();
            assert_eq!(disk.length(), whole.len() as u64);
            let mut read = Vec::new();
            disk.whole().read_to_end(&mut read).unwrap();
            assert!(read == whole);
            // Any part, also one that begins in the middle of a file and has the end of it.
            let length = whole.len() as u64;
            let wanted = [
                4000..9000,
                100..101,
                4096 + 4090..4096 + 4110,
                length - 3..length,
            ];
            let mut count = 0;
            disk.read_each(&wanted, &mut |index, bytes| {
                assert_eq!(index, count);
                count += 1;
                let one = &wanted[index];
                assert!(
                    bytes == whole[one.start as usize..one.end as usize],
                    "{one:?}"
                );
                Ok(())
            })
            .unwrap();
            assert_eq!(count, wanted.len());
            assert!(disk.take(length - 1, 2).is_err());
            // Its pieces are those of the written one, by the list that is made of it.
            let sums = Sums::of(&mut disk.whole()).unwrap();
            assert_eq!(sums, Sums::of(&mut &whole[..]).unwrap());
            for piece in 0..pieces::count(length) {
                let place = pieces::place(piece, length);
                let bytes = disk.take(place.start, (place.end - place.start) as usize);
                assert!(sums.is(piece, &bytes.unwrap()), "{piece} of {PIECE}");
            }
        }
    }

    #[test]
    fn x_fr36_the_names_need_only_the_tables_and_a_file_only_its_blocks() {
        let (image, _) = sample();
        let size = image.len() as u64;
        let from = Arc::new(Asked(image, Mutex::default(), size));
        let ahead = Ahead::of(Arc::clone(&from) as _).unwrap();
        let tables = std::mem::take(&mut *from.1.lock().unwrap());
        assert_eq!((tables.len(), &tables[0]), (2, &(0..96)));
        // Kept from before, nothing is read for the names.
        let mut kept = ahead.parts().map(|(at, part)| (at, part.to_vec()));
        let (_, beginning) = kept.next().unwrap();
        let (at, tables) = kept.next().unwrap();
        assert!(kept.next().is_none());
        drop(kept);
        let ahead = Ahead::with(Arc::clone(&from) as _, beginning, at, tables);
        let disk = Disk::of(ahead, None).unwrap();
        disk.take(disk.length() - 4096, 4096).unwrap();
        assert!(from.1.lock().unwrap().is_empty());
        // The file of a part of it is all of it: a block and the end.
        let along = disk.along(5000..5001).unwrap();
        assert_eq!(along.as_slice(), std::slice::from_ref(&(4096..4096 + 4103)));
        // The first bytes of the only file are in its first block, and its end is not read.
        disk.take(4096, 10).unwrap();
        assert_eq!(
            from.1.lock().unwrap().as_slice(),
            &[Range {
                start: 96,
                end: 96 + 4096
            }]
        );
    }

    #[test]
    fn x_fr36_what_is_asked_for_first_comes_first_wherever_the_image_has_it() {
        let (image, _) = sample();
        let size = image.len() as u64;
        let from = Arc::new(Asked(image, Mutex::default(), size));
        let disk = Disk::of(Ahead::of(Arc::clone(&from) as _).unwrap(), None).unwrap();
        from.1.lock().unwrap().clear();
        // The end of the file is behind its first block in the image.
        let mut asked = Vec::new();
        disk.read_each(&[8192..8199, 4096..4100], &mut |_, _| {
            asked.push(from.1.lock().unwrap().len());
            Ok(())
        })
        .unwrap();
        assert_eq!(asked, [1, 2]);
        let places = from.1.lock().unwrap();
        assert!(places[0].start > places[1].start, "{places:?}");
    }

    #[test]
    fn x_fr36_what_is_whole_before_the_image_ends_early_is_given() {
        let (image, _) = sample();
        let size = image.len() as u64;
        let kept = Ahead::of(Arc::new(image.clone())).unwrap();
        let parts: Vec<_> = kept.parts().map(|(at, part)| (at, part.to_vec())).collect();
        // The first block comes, and the one with the end of the file does not.
        let from = Arc::new(Asked(image, Mutex::default(), size.min(96 + 4096)));
        let (at, tables) = parts[1].clone();
        let disk = Disk::of(Ahead::with(from, parts[0].1.clone(), at, tables), None).unwrap();
        let mut given = Vec::new();
        let read = disk.read_each(&[4096..4100, 8192..8199], &mut |index, _| {
            given.push(index);
            Ok(())
        });
        assert_eq!(read.unwrap_err().kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(given, [0]);
    }
}
