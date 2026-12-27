//! The disk of a system that is not made: any part of it is made of the publisher's squashfs as it is asked
//! for. It is byte for byte the disk that an install writes of the same image ([`super::squashfs::read`]).
//!
//! The names, the owners and the places of all files are in the squashfs' tables, which are less than a
//! hundredth of it and are read first. With them it is known which block of the image has each byte of the disk.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dsx_files::bytes::{length_of, Bytes, Taker};
use dsx_files::features::Places;

use super::erofs::{Later, Writer};
use super::squashfs::{self, Contents};
use super::wrong;

/// What a file's data begins at a multiple of.
pub(super) const BLOCK: u64 = 4096;
/// How much of a long file comes at once. A server far away takes a third of a second to answer, in which
/// it could have sent about so much.
const AHEAD: u64 = 4 << 20;
/// The most bytes of the disk that are made at once, as they are in memory meanwhile.
const AT_ONCE: u64 = 64 << 20;

/// How long this program took so far to unpack blocks, in nanoseconds.
static UNPACKED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn unpack_took() -> Duration {
    Duration::from_nanos(UNPACKED.load(Ordering::Relaxed))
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

/// The disk of a squashfs.
pub struct Disk {
    image: Ahead,
    contents: Contents,
    written: Written,
    /// Where each file's data is, in the order of the disk.
    files: Vec<Later>,
    length: u64,
}

/// Bytes of a block that belong to a part of the disk that is asked for.
struct Share {
    /// Which of those that are asked for, and where in it.
    part: usize,
    at: usize,
    /// Where they are in the block.
    from: usize,
    length: usize,
}

impl Disk {
    /// The disk with the files where `places` has them, or one after the other as an install writes them.
    pub fn of(image: Ahead, places: Option<&Places>) -> io::Result<Self> {
        Self::named(image, places, &mut |_, _| ())
    }

    /// The same. `named` hears each file's path, and its number or the path that it is another name of.
    pub(super) fn named(
        image: Ahead,
        places: Option<&Places>,
        named: squashfs::Named<'_>,
    ) -> io::Result<Self> {
        let mut written = Written::default();
        let mut writer = Writer::new(&mut written)?;
        let contents = squashfs::lay(&image, &mut writer, named)?;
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
        Ok(Self {
            image,
            contents,
            written,
            files,
            length,
        })
    }

    /// Where the disk of `image` has the files at these paths. One that the image does not have has no part.
    pub fn parts_of(
        image: Ahead,
        places: &Places,
        paths: &BTreeSet<&str>,
    ) -> io::Result<Vec<Range<u64>>> {
        let plain = |path: &[u8]| path.strip_prefix(b"/").unwrap_or(path).to_vec();
        let wanted: BTreeSet<Vec<u8>> = paths.iter().map(|path| plain(path.as_bytes())).collect();
        // A file with several names is known by the first, which may be none of these.
        let (mut numbers, mut first) = (BTreeSet::new(), BTreeMap::new());
        let disk = Self::named(image, Some(places), &mut |path, file| {
            let path = plain(path);
            let number = match file {
                Ok(number) => {
                    first.insert(path.clone(), number);
                    Some(number)
                }
                Err(name) => first.get(&plain(name)).copied(),
            };
            if wanted.contains(&path) {
                numbers.extend(number);
            }
        })?;
        let files = disk
            .files
            .iter()
            .filter(|file| numbers.contains(&file.file));
        Ok(files.map(|file| file.at..file.at + file.size).collect())
    }

    /// Where each file's data is, in the order of the disk.
    pub(super) fn files(&self) -> &[Later] {
        &self.files
    }

    /// How many files the image has, also empty ones.
    pub(super) fn count(&self) -> usize {
        self.contents.files.len()
    }

    /// How long the disk is.
    pub fn length(&self) -> u64 {
        self.length
    }

    /// All of it from the start on, for who makes the list of its pieces.
    pub fn whole(&self) -> impl Read + '_ {
        Whole {
            disk: self,
            at: 0,
            now: io::Cursor::new(Vec::new()),
        }
    }

    /// Adds the bytes of `file` that the part `index`, which is `wanted` of the disk, has to what is needed of
    /// each block of the image, by the block's place and its length word.
    fn needs(
        &self,
        file: &Later,
        index: usize,
        wanted: &Range<u64>,
        blocks: &mut BTreeMap<(u64, u64), Vec<Share>>,
    ) -> io::Result<()> {
        let broken = || wrong("the squashfs is broken");
        let data = &self.contents.files[file.file as usize];
        let whole = self.contents.whole as u64;
        let from = wanted.start.max(file.at) - file.at;
        let to = wanted.end.min(file.at + file.size) - file.at;
        let mut place = data.place;
        let full = data.blocks.len() as u64 * whole;
        for (number, &word) in (0..).zip(&data.blocks) {
            let block = number * whole..((number + 1) * whole).min(file.size);
            let (first, last) = (from.max(block.start), to.min(block.end));
            let stored = squashfs::stored(word);
            // One without bytes is a hole, which the disk has as zeros.
            if first < last && stored > 0 {
                blocks.entry((place, word)).or_default().push(Share {
                    part: index,
                    at: (file.at + first - wanted.start) as usize,
                    from: (first - block.start) as usize,
                    length: (last - first) as usize,
                });
            }
            place += stored;
        }
        // The end of the file, which is in a block with those of others.
        let first = from.max(full);
        if first < to {
            let (end, at) = data.end.ok_or_else(broken)?;
            let &(place, word) = self.contents.ends.get(end as usize).ok_or_else(broken)?;
            blocks.entry((place, word)).or_default().push(Share {
                part: index,
                at: (file.at + first - wanted.start) as usize,
                from: (at + first - full) as usize,
                length: (to - first) as usize,
            });
        }
        Ok(())
    }

    /// Makes the parts `wanted`, and gives `got` each with its number, counted from `before` on.
    fn make(&self, wanted: &[Range<u64>], before: usize, got: Taker<'_>) -> io::Result<()> {
        let mut parts = Vec::with_capacity(wanted.len());
        let mut blocks = BTreeMap::new();
        for (index, one) in wanted.iter().enumerate() {
            let mut part = vec![0; length_of(one)?];
            for (at, bytes) in &self.written.parts {
                let (first, last) = (one.start.max(*at), one.end.min(at + bytes.len() as u64));
                if first < last {
                    let from = (first - at) as usize..(last - at) as usize;
                    let to = (first - one.start) as usize..(last - one.start) as usize;
                    part[to].copy_from_slice(&bytes[from]);
                }
            }
            parts.push(part);
            let next = self
                .files
                .partition_point(|file| file.at + file.size <= one.start);
            let files = self.files[next..].iter();
            for file in files.take_while(|file| file.at < one.end) {
                self.needs(file, index, one, &mut blocks)?;
            }
        }
        // How many blocks each part waits for.
        let mut left = vec![0; parts.len()];
        blocks
            .values()
            .flatten()
            .for_each(|share| left[share.part] += 1);
        let blocks: Vec<_> = blocks.into_iter().collect();
        let places: Vec<_> = (blocks.iter())
            .map(|((place, word), _)| *place..place + squashfs::stored(*word))
            .collect();
        let mut unpacker = self.contents.unpacker();
        let mut given = 0;
        // Each part as soon as it and those before it are whole, so that nobody waits for all of them.
        let mut give = |parts: &mut Vec<Vec<u8>>, left: &[usize]| {
            while given < parts.len() && left[given] == 0 {
                given += 1;
                got(before + given - 1, std::mem::take(&mut parts[given - 1]))?;
            }
            io::Result::Ok(())
        };
        give(&mut parts, &left)?;
        let read = self.image.read_each(&places, &mut |index, stored| {
            let ((_, word), shares) = &blocks[index];
            let began = Instant::now();
            let block = self.contents.unpack(&mut unpacker, stored, *word)?;
            UNPACKED.fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
            for share in shares {
                let own = block
                    .get(share.from..)
                    .and_then(|own| own.get(..share.length));
                let own = own.ok_or_else(|| wrong("the squashfs is broken"))?;
                parts[share.part][share.at..][..share.length].copy_from_slice(own);
                left[share.part] -= 1;
            }
            give(&mut parts, &left)
        });
        read
    }
}

impl Bytes for Disk {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let end = at.checked_add(into.len() as u64);
        let end = end.filter(|end| *end <= self.length);
        let wanted = at..end.ok_or(io::ErrorKind::UnexpectedEof)?;
        self.make(&[wanted], 0, &mut |_, bytes| {
            into.copy_from_slice(&bytes);
            Ok(())
        })
    }

    fn read_each(&self, wanted: &[Range<u64>], got: Taker<'_>) -> io::Result<()> {
        if wanted.iter().any(|one| one.end > self.length) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut done = 0;
        while done < wanted.len() {
            let mut bytes = 0;
            let rest = &wanted[done..];
            let count = rest.iter().take_while(|one| {
                let is_first = bytes == 0;
                bytes += one.end.saturating_sub(one.start);
                is_first || bytes <= AT_ONCE
            });
            let count = count.count();
            self.make(&rest[..count], done, got)?;
            done += count;
        }
        Ok(())
    }

    /// The rest of the files that `part` has some of. Of a long one, what is behind it.
    fn along(&self, part: Range<u64>) -> io::Result<Range<u64>> {
        let mut along = part.clone();
        let next = self
            .files
            .partition_point(|file| file.at + file.size <= part.start);
        let files = self.files[next..].iter();
        for file in files.take_while(|file| file.at < part.end) {
            let end = file.at + file.size;
            if file.size <= AHEAD {
                along.start = along.start.min(file.at);
                along.end = along.end.max(end);
            } else {
                along.end = along.end.max(end.min(part.start + AHEAD));
            }
        }
        Ok(along)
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
            let end = self.disk.length.min(self.at + AT_ONCE);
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
        // With a part of it comes all of it: a block and the end.
        assert_eq!(disk.along(5000..5001).unwrap(), 4096..4096 + 4103);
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
