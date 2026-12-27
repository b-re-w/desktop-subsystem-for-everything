//! What a guest's system is made of, by its own packages: each is a feature, which comes and goes as one.
//!
//! The list is made with the disk, from what the guest's own package tool says of its files. The disk has
//! each package's files together, and a package begins at a [`PIECE`], so a piece is of one feature or of
//! none. What no package has is before them all.
//!
//! The list stays in a file, of which a lookup reads a few words. It is asked for a piece that is not there,
//! and never for one that is. All numbers are little-endian:
//!
//! - the head: the mark, how many features there are, how many files, and where the disk's files end;
//! - for each feature, in the order of the disk, its first piece, the one after its last, and where in the list
//!   its name, its needs and its apps are;
//! - for each file, in the order that the image has them, the block it begins at;
//! - the names, each after its length, the needs, each list after its length, and the apps, each list as text
//!   with a line for each, after its length.

use std::collections::BTreeSet;
use std::io;
use std::ops::Range;

use crate::bytes::Bytes;
use crate::pieces::PIECE;

const MAGIC: &[u8; 8] = b"dsxfeat2";
const HEAD: usize = 24;
const RECORD: usize = 20;
/// The longest name, and the most needs of one feature.
const MOST: usize = 1 << 12;

/// A package of the guest's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    pub name: String,
    /// Its pieces of the disk. None for one that is only there for what it needs.
    pub pieces: Range<u64>,
    /// The features that it does not work without, by their numbers.
    pub needs: Vec<u32>,
    /// The apps that it has for the guest's menu, by the names that the guest has for them.
    pub apps: Vec<String>,
}

/// Where the disk has the data of each file of the image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// The first block of each, and 0 for an empty one.
    pub blocks: Vec<u32>,
    /// The byte after the last of them.
    pub end: u64,
}

fn broken() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "the list of the features is broken",
    )
}

fn word(bytes: &[u8]) -> u32 {
    let first = bytes.first_chunk().copied();
    u32::from_le_bytes(first.unwrap_or_default())
}

/// The list as its file has it. The features are in the order of the disk.
pub fn bytes(features: &[Feature], places: &Places) -> io::Result<Vec<u8>> {
    let small = |number: usize| u32::try_from(number).map_err(|_| broken());
    let texts = HEAD + features.len() * RECORD + places.blocks.len() * 4;
    let (mut records, mut more) = (Vec::new(), Vec::new());
    for one in features {
        let apps = one.apps.join("\n");
        if one.name.len() > MOST || one.needs.len() > MOST || apps.len() > MOST {
            return Err(broken());
        }
        let name = small(texts + more.len())?;
        more.extend(small(one.name.len())?.to_le_bytes());
        more.extend(one.name.as_bytes());
        let needs = small(texts + more.len())?;
        more.extend(small(one.needs.len())?.to_le_bytes());
        more.extend(one.needs.iter().flat_map(|need| need.to_le_bytes()));
        let of_apps = small(texts + more.len())?;
        more.extend(small(apps.len())?.to_le_bytes());
        more.extend(apps.as_bytes());
        let (start, end) = (one.pieces.start as usize, one.pieces.end as usize);
        for number in [small(start)?, small(end)?, name, needs, of_apps] {
            records.extend(number.to_le_bytes());
        }
    }
    let mut list = MAGIC.to_vec();
    list.extend(small(features.len())?.to_le_bytes());
    list.extend(small(places.blocks.len())?.to_le_bytes());
    list.extend(places.end.to_le_bytes());
    list.extend(records);
    list.extend(places.blocks.iter().flat_map(|block| block.to_le_bytes()));
    list.extend(more);
    Ok(list)
}

/// The list in its file, or wherever it is.
pub struct Features<B> {
    from: B,
    count: u32,
    files: u32,
    end: u64,
}

impl<B: Bytes> Features<B> {
    pub fn open(from: B) -> io::Result<Self> {
        let head = from.take(0, HEAD)?;
        if !head.starts_with(MAGIC) {
            return Err(broken());
        }
        Ok(Self {
            from,
            count: word(&head[8..]),
            files: word(&head[12..]),
            end: u64::from(word(&head[16..])) | u64::from(word(&head[20..])) << 32,
        })
    }

    /// How many features there are.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// Where the files are, all of them: for who lays out the disk.
    pub fn places(&self) -> io::Result<Places> {
        let at = HEAD as u64 + u64::from(self.count) * RECORD as u64;
        let bytes = self.from.take(at, self.files as usize * 4)?;
        Ok(Places {
            blocks: bytes.chunks_exact(4).map(word).collect(),
            end: self.end,
        })
    }

    fn record(&self, feature: u32) -> io::Result<[u32; 5]> {
        if feature >= self.count {
            return Err(broken());
        }
        let at = HEAD as u64 + u64::from(feature) * RECORD as u64;
        let bytes = self.from.take(at, RECORD)?;
        Ok([0, 4, 8, 12, 16].map(|at| word(&bytes[at..])))
    }

    /// What is at `at` after its length, whose parts are `size` bytes.
    fn listed(&self, at: u32, size: usize) -> io::Result<Vec<u8>> {
        let length = word(&self.from.take(at.into(), 4)?) as usize;
        if length > MOST {
            return Err(broken());
        }
        self.from.take(u64::from(at) + 4, length * size)
    }

    fn needs(&self, record: [u32; 5]) -> io::Result<Vec<u32>> {
        let needs = self.listed(record[3], 4)?;
        Ok(needs.chunks_exact(4).map(word).collect())
    }

    pub fn get(&self, feature: u32) -> io::Result<Feature> {
        let record = self.record(feature)?;
        let text = |at: u32| String::from_utf8(self.listed(at, 1)?).map_err(|_| broken());
        Ok(Feature {
            name: text(record[2])?,
            pieces: record[0].into()..record[1].into(),
            needs: self.needs(record)?,
            apps: text(record[4])?.lines().map(str::to_owned).collect(),
        })
    }

    /// Which feature a piece is of.
    pub fn find(&self, piece: u64) -> io::Result<Option<u32>> {
        // The last one that begins at the piece or before it.
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let middle = low + (high - low) / 2;
            match u64::from(self.record(middle)?[0]) <= piece {
                true => low = middle + 1,
                false => high = middle,
            }
        }
        let Some(last) = low.checked_sub(1) else {
            return Ok(None);
        };
        let end = self.record(last)?[1];
        Ok((piece < end.into()).then_some(last))
    }

    /// The pieces that belong with `piece`: those of its feature, and those of what this needs and nobody used
    /// yet, as `is_there` says when it knows no piece of it. What has some pieces is used already, and what
    /// it needs came with it. So nothing belongs with a piece of a feature that is used already: the guest starts
    /// with a little of many, most of which nobody opens after that.
    pub fn with(
        &self,
        piece: u64,
        is_there: &dyn Fn(&Range<u64>) -> bool,
    ) -> io::Result<Vec<Range<u64>>> {
        let Some(own) = self.find(piece)? else {
            return Ok(Vec::new());
        };
        let mut seen = BTreeSet::from([own]);
        let record = self.record(own)?;
        let mut with = Vec::new();
        with.push(record[0].into()..record[1].into());
        if is_there(&with[0]) {
            return Ok(Vec::new());
        }
        let mut left = self.needs(record)?;
        while let Some(next) = left.pop() {
            if !seen.insert(next) {
                continue;
            }
            let record = self.record(next)?;
            let pieces = record[0].into()..record[1].into();
            if !pieces.is_empty() {
                if is_there(&pieces) {
                    continue;
                }
                with.push(pieces);
            }
            left.extend(self.needs(record)?);
        }
        Ok(with)
    }
}

/// The feature that ends at the next whole piece after `end` bytes begins at this byte.
pub fn next_place(end: u64) -> u64 {
    end.next_multiple_of(PIECE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(name: &str, pieces: Range<u64>, needs: &[u32]) -> Feature {
        Feature {
            name: name.into(),
            pieces,
            needs: needs.to_vec(),
            apps: Vec::new(),
        }
    }

    /// `all` needs `python` and has no file, `python` needs `libc` and itself is needed by `lib`.
    fn sample() -> (Vec<Feature>, Places) {
        let mut all = vec![
            one("all", 2..2, &[3]),
            one("lib", 2..5, &[3, 2]),
            one("libc", 5..9, &[]),
            one("python", 9..10, &[2, 1]),
        ];
        all[1].apps = vec!["org.a".into(), "org.b".into()];
        let places = Places {
            blocks: vec![1, 0, 40],
            end: 10 * PIECE,
        };
        (all, places)
    }

    #[test]
    fn x_fr38_a_feature_is_found_by_any_of_its_pieces_without_reading_the_list() {
        let (all, places) = sample();
        let list = Features::open(bytes(&all, &places).unwrap()).unwrap();
        assert_eq!(list.places().unwrap(), places);
        assert_eq!(list.count(), 4);
        for (number, one) in (0..).zip(&all) {
            assert_eq!(list.get(number).unwrap(), *one);
            for piece in one.pieces.clone() {
                assert_eq!(list.find(piece).unwrap(), Some(number));
            }
        }
        for nobodys in [0, 1, 10, 1 << 40] {
            assert_eq!(list.find(nobodys).unwrap(), None);
        }
        assert!(list.get(4).is_err());
        assert!(Features::open(b"dsxfeat0................".to_vec()).is_err());
        let none = bytes(&[], &Places::default()).unwrap();
        assert_eq!(Features::open(none).unwrap().find(0).unwrap(), None);
    }

    #[test]
    fn x_fr38_with_a_piece_comes_its_feature_and_what_it_needs_and_nobody_used() {
        let (all, places) = sample();
        let list = Features::open(bytes(&all, &places).unwrap()).unwrap();
        assert_eq!(list.with(0, &|_| false).unwrap(), []);
        let mut with = list.with(9, &|_| false).unwrap();
        with.sort_by_key(|pieces| pieces.start);
        assert_eq!(with, [2..5, 5..9, 9..10]);
        // Of what is used already only the pieces come that somebody reads.
        let with = list.with(9, &|pieces| *pieces == (5..9)).unwrap();
        assert_eq!(with, [9..10, 2..5]);
        // One of which some is there was opened before, or is of what the guest starts with.
        let with = list.with(3, &|pieces| *pieces == (2..5)).unwrap();
        assert_eq!(with, []);
    }
}
