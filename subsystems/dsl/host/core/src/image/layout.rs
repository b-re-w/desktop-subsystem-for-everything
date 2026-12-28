//! Where the disk of an image has each file's data, and which blocks of the publisher's squashfs that is made of.
//!
//! It is a file beside the disk, which is written once and shown as memory ([`dsx_memory::shown_file`]): of it only
//! what is looked at is there, and the host takes that back when it needs the room. It has nothing that the disk has
//! itself. The names, the owners and the times of the files are the last part of the disk, which is made with this.
//!
//! ```text
//! 0      the mark, what it was made of, and the SHA-256 of all from byte 72 on
//! 72     how long the disk is, where the names begin, how much a block of the squashfs holds, how it is
//!        compressed, and the numbers of files, words and ends
//! 112    the first block of the disk
//! ...    the files, in the order of the disk; the length words of their blocks; the blocks of files' ends
//! ```

use std::collections::BTreeMap;
use std::io;
use std::ops::Range;

use dsx_files::bytes::{length_of, Bytes, Taker};
use dsx_files::pieces::Sum;
use sha2::{Digest, Sha256};

use super::comes::{unpacked, BLOCK};
use super::erofs::Later;
use super::squashfs::{self, Contents, Unpacker};
use super::wrong;

const MAGIC: &[u8; 8] = b"dsllay01";
/// What the sum is of begins here.
const SUMMED: usize = 72;
const BEGINNING: usize = 112;
const FILES: usize = BEGINNING + BLOCK as usize;
/// The first block of the disk's of a file and where its first is in the image, its size, the block with its end and
/// where there, and which of the words is its first.
const FILE: usize = 32;
const END: usize = 12;
/// A file without an end of its own.
const NONE: u32 = u32::MAX;

fn broken() -> io::Error {
    wrong("where the disk has its files is broken")
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
}

pub struct Layout<B> {
    bytes: B,
    files: usize,
    words: usize,
    ends: usize,
}

struct File {
    at: u64,
    size: u64,
    place: u64,
    end: Option<(u32, u32)>,
    word: usize,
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

/// What to get of the image for some parts of the disk. It needs the layout no more.
pub(crate) struct Plan {
    parts: Vec<Vec<u8>>,
    /// The place and the length word of each block, and who needs some of it.
    blocks: Vec<((u64, u32), Vec<Share>)>,
    whole: usize,
    how: u64,
}

impl Layout<Vec<u8>> {
    /// The layout of a disk that begins with `beginning`, has its names from `names` to `length`, and the data of
    /// `files` in this order. `source` is what tells it from that of another image.
    pub(super) fn of(
        contents: &Contents,
        files: &[Later],
        beginning: &[u8],
        names: u64,
        length: u64,
        source: &Sum,
    ) -> io::Result<Self> {
        let small = |number: u64| u32::try_from(number).map_err(|_| broken());
        let mut words = Vec::new();
        let ends = contents.ends.len();
        let mut bytes = Vec::with_capacity(FILES + files.len() * FILE + ends * END);
        bytes.extend(MAGIC);
        bytes.extend(source);
        bytes.extend([0; 32]);
        bytes.extend(length.to_le_bytes());
        bytes.extend(names.to_le_bytes());
        for number in [contents.whole as u64, contents.how] {
            bytes.extend(small(number)?.to_le_bytes());
        }
        let count: usize = (files.iter())
            .map(|file| contents.files[file.file as usize].blocks.len())
            .sum();
        for number in [files.len(), count, ends, 0] {
            bytes.extend(small(number as u64)?.to_le_bytes());
        }
        bytes.extend(&beginning[..BLOCK as usize]);
        for file in files {
            let data = &contents.files[file.file as usize];
            let (end, end_at) = match data.end {
                Some((end, at)) => (small(end)?, small(at)?),
                None => (NONE, 0),
            };
            bytes.extend(small(file.at / BLOCK)?.to_le_bytes());
            bytes.extend(small(words.len() as u64 / 4)?.to_le_bytes());
            bytes.extend(file.size.to_le_bytes());
            bytes.extend(data.place.to_le_bytes());
            bytes.extend(end.to_le_bytes());
            bytes.extend(end_at.to_le_bytes());
            for &word in &data.blocks {
                words.extend(small(word)?.to_le_bytes());
            }
        }
        bytes.append(&mut words);
        for &(place, word) in &contents.ends {
            bytes.extend(place.to_le_bytes());
            bytes.extend(small(word)?.to_le_bytes());
        }
        let sum: Sum = Sha256::digest(&bytes[SUMMED..]).into();
        bytes[SUMMED - 32..SUMMED].copy_from_slice(&sum);
        Self::open(bytes, source)
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

impl<B: AsRef<[u8]>> Layout<B> {
    /// What [`Layout::of`] made of `source`. An error for anything else.
    pub fn open(bytes: B, source: &Sum) -> io::Result<Self> {
        let all = bytes.as_ref();
        if all.len() < FILES || !all.starts_with(MAGIC) || all[8..40] != source[..] {
            return Err(broken());
        }
        if Sha256::digest(&all[SUMMED..])[..] != all[SUMMED - 32..SUMMED] {
            return Err(broken());
        }
        let [files, words, ends] = [96, 100, 104].map(|at| u32_at(all, at) as usize);
        if all.len() != FILES + files * FILE + words * 4 + ends * END {
            return Err(broken());
        }
        Ok(Self {
            bytes,
            files,
            words,
            ends,
        })
    }

    fn all(&self) -> &[u8] {
        self.bytes.as_ref()
    }

    /// How long the disk is.
    pub fn length(&self) -> u64 {
        u64_at(self.all(), 72)
    }

    /// The part of the disk with the names of the files and all that is said of them. No server is asked for it.
    pub fn names(&self) -> Range<u64> {
        u64_at(self.all(), 80)..self.length()
    }

    fn file(&self, index: usize) -> File {
        let file = &self.all()[FILES + index * FILE..][..FILE];
        let end = u32_at(file, 24);
        File {
            at: u64::from(u32_at(file, 0)) * BLOCK,
            word: u32_at(file, 4) as usize,
            size: u64_at(file, 8),
            place: u64_at(file, 16),
            end: (end != NONE).then(|| (end, u32_at(file, 28))),
        }
    }

    /// The length words of the blocks of a file that begin at this one.
    fn words(&self, from: usize, count: u64) -> io::Result<impl Iterator<Item = u32> + '_> {
        let words = &self.all()[FILES + self.files * FILE..][..self.words * 4];
        let words = words.get(from * 4..).ok_or_else(broken)?;
        let count = usize::try_from(count).ok().and_then(|it| it.checked_mul(4));
        let words = count.and_then(|count| words.get(..count));
        Ok(words
            .ok_or_else(broken)?
            .chunks_exact(4)
            .map(|word| u32_at(word, 0)))
    }

    /// The files that have some of `part`, in the order of the disk.
    fn files_in(&self, part: Range<u64>) -> impl Iterator<Item = File> + '_ {
        let (mut low, mut high) = (0, self.files);
        while low < high {
            let middle = low + (high - low) / 2;
            let file = self.file(middle);
            match file.at + file.size <= part.start {
                true => low = middle + 1,
                false => high = middle,
            }
        }
        let files = (low..self.files).map(|index| self.file(index));
        files.take_while(move |file| file.at < part.end)
    }

    /// Where the files are that have some of `part`.
    pub fn along(&self, part: Range<u64>) -> Vec<Range<u64>> {
        let files = self.files_in(part);
        files.map(|file| file.at..file.at + file.size).collect()
    }

    /// What of the image has `wanted`. The part with the names is left as zeros.
    pub(crate) fn plan(&self, wanted: &[Range<u64>]) -> io::Result<Plan> {
        let mut parts = Vec::with_capacity(wanted.len());
        let mut blocks = BTreeMap::new();
        for (index, one) in wanted.iter().enumerate() {
            if one.end > self.length() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let mut part = vec![0; length_of(one)?];
            overlay(&mut part, one, 0, &self.all()[BEGINNING..FILES]);
            parts.push(part);
            for file in self.files_in(one.clone()) {
                self.needs(&file, index, one, &mut blocks)?;
            }
        }
        let mut blocks: Vec<_> = blocks.into_iter().collect();
        // The first of the parts that need it is the first of its shares.
        blocks.sort_by_key(|((place, _), shares)| (turn(shares[0].part, wanted.len()), *place));
        Ok(Plan {
            parts,
            blocks,
            whole: u32_at(self.all(), 88) as usize,
            how: u32_at(self.all(), 92).into(),
        })
    }

    /// Adds the bytes of `file` that the part `index`, which is `wanted` of the disk, has to what is needed of
    /// each block of the image, by the block's place and its length word.
    fn needs(
        &self,
        file: &File,
        index: usize,
        wanted: &Range<u64>,
        blocks: &mut BTreeMap<(u64, u32), Vec<Share>>,
    ) -> io::Result<()> {
        let whole = u64::from(u32_at(self.all(), 88));
        let from = wanted.start.max(file.at) - file.at;
        let to = wanted.end.min(file.at + file.size) - file.at;
        let count = match file.end {
            None => file.size.div_ceil(whole),
            Some(_) => file.size / whole,
        };
        let mut place = file.place;
        for (number, word) in (0..).zip(self.words(file.word, count)?) {
            let block = number * whole..((number + 1) * whole).min(file.size);
            let (first, last) = (from.max(block.start), to.min(block.end));
            let stored = squashfs::stored(word.into());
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
        let full = count * whole;
        let first = from.max(full);
        if first < to {
            let (end, at) = file.end.ok_or_else(broken)?;
            let ends = &self.all()[FILES + self.files * FILE + self.words * 4..];
            if end as usize >= self.ends {
                return Err(broken());
            }
            let end = &ends[end as usize * END..][..END];
            let block = (u64_at(end, 0), u32_at(end, 8));
            blocks.entry(block).or_default().push(Share {
                part: index,
                at: (file.at + first - wanted.start) as usize,
                from: (u64::from(at) + first - full) as usize,
                length: (to - first) as usize,
            });
        }
        Ok(())
    }
}

/// Puts into `part`, which is `wanted` of the disk, what it has of `bytes`, which are at `at`.
pub(super) fn overlay(part: &mut [u8], wanted: &Range<u64>, at: u64, bytes: &[u8]) {
    let (first, last) = (
        wanted.start.max(at),
        wanted.end.min(at + bytes.len() as u64),
    );
    if first < last {
        let from = (first - at) as usize..(last - at) as usize;
        let to = (first - wanted.start) as usize..(last - wanted.start) as usize;
        part[to].copy_from_slice(&bytes[from]);
    }
}

/// The most parts that somebody waits for some of. Nobody waits for one of more, such as an install's.
const WAITED_FOR: usize = 512;
/// In how many turns the image is asked for the parts behind the first. In each its blocks are asked for in the
/// image's order: a server may give the whole file to who asks for parts of it in too wild an order, and Apache does
/// after 20 steps back.
const TURNS: usize = 16;
/// The least parts in a turn: blocks that follow each other are one stretch then.
const IN_A_TURN: usize = 8;

/// In which turn the blocks of the part `part` of `count` are asked for. The first part is what somebody waits for, and
/// the others are in the order in which they are likely to be read. They are given on in that order, so a block of the
/// first that came last would hold up all of them.
fn turn(part: usize, count: usize) -> usize {
    match part {
        _ if count > WAITED_FOR => 0,
        0 => 0,
        _ => 1 + (part - 1) / (count - 1).div_ceil(TURNS).max(IN_A_TURN),
    }
}

impl Plan {
    /// The parts as they are so far, for who has some of them.
    pub(super) fn parts(&mut self) -> &mut [Vec<u8>] {
        &mut self.parts
    }

    /// Gets it from `image`, and gives `got` each part with its number, counted from `before` on: each as soon as it
    /// and those before it are whole, so that nobody waits for all of them.
    pub(crate) fn get(self, image: &dyn Bytes, before: usize, got: Taker<'_>) -> io::Result<()> {
        let Plan {
            mut parts,
            blocks,
            whole,
            how,
        } = self;
        // How many blocks each part waits for.
        let mut left = vec![0; parts.len()];
        let shares = blocks.iter().flat_map(|(_, shares)| shares);
        shares.for_each(|share| left[share.part] += 1);
        let places: Vec<_> = (blocks.iter())
            .map(|((place, word), _)| *place..place + squashfs::stored((*word).into()))
            .collect();
        let mut unpacker = Unpacker::new(how);
        let mut given = 0;
        let mut give = |parts: &mut Vec<Vec<u8>>, left: &[usize]| {
            while given < parts.len() && left[given] == 0 {
                given += 1;
                got(before + given - 1, std::mem::take(&mut parts[given - 1]))?;
            }
            io::Result::Ok(())
        };
        give(&mut parts, &left)?;
        if places.is_empty() {
            return Ok(());
        }
        image.read_each(&places, &mut |index, stored| {
            let ((_, word), shares) = &blocks[index];
            let block = unpacked(|| unpacker.block(stored, (*word).into(), whole))?;
            for share in shares {
                let own = block
                    .get(share.from..)
                    .and_then(|own| own.get(..share.length));
                let own = own.ok_or_else(broken)?;
                parts[share.part][share.at..][..share.length].copy_from_slice(own);
                left[share.part] -= 1;
            }
            give(&mut parts, &left)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr36_the_first_part_is_alone_in_the_first_turn_and_a_question_steps_back_seldom() {
        for count in 1..=WAITED_FOR {
            let turns: Vec<_> = (0..count).map(|part| turn(part, count)).collect();
            assert_eq!(turns.iter().filter(|turn| **turn == 0).count(), 1);
            assert!(turns.is_sorted());
            // Each turn may begin before the end of the one before it.
            assert!(turns[count - 1] <= TURNS, "{count}");
        }
        assert_eq!([turn(1, 128), turn(8, 128), turn(9, 128)], [1, 1, 2]);
        // An install's are in the image's order.
        assert!((0..=WAITED_FOR).all(|part| turn(part, WAITED_FOR + 1) == 0));
    }
}
