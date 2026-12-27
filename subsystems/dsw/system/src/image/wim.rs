//! The installed systems in one file (WIM), as its maker's description of the form has it: every file that
//! is in any of them once, known by its SHA-1, and for each system the tree of its folders.

use std::collections::HashMap;
use std::io;

use dsw_nt::bytes::{array, part, place, u16_at, u32_at, u64_at, wide};
use sha1::{Digest, Sha1};

use super::{lzx, wrong, Bytes};

const MAGIC: &[u8; 8] = b"MSWIM\0\0\0";
const HEADER: usize = 208;
/// Of the file's marks: what is packed is packed so.
const LZX: u32 = 0x4_0000;

// The marks of one thing in it.
const IS_TREE: u8 = 2;
const IS_PACKED: u8 = 4;
/// Parts of it are elsewhere, or it is packed together with others.
const IS_OTHERWISE: u8 = 0x18;

/// The longest file that is read as one, and the longest list.
const LONGEST: u64 = 1 << 30;

/// How many parts of a file are worth a thread: half a MiB of it unpacked.
const EACH: usize = 16;

/// What a file is known by.
type Sum = [u8; 20];

/// A stretch of the file: where it is, how long it is there and unpacked.
#[derive(Debug, Clone, Copy)]
struct Stored {
    at: u64,
    len: u64,
    whole: u64,
    marks: u8,
}

/// A system in the file, as the file's own list of them says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edition {
    /// Such as `Professional`.
    pub id: String,
    pub name: String,
    index: usize,
}

pub struct Installed<B> {
    bytes: B,
    pub editions: Vec<Edition>,
    files: HashMap<Sum, Stored>,
    trees: Vec<(Sum, Stored)>,
}

/// The folders of one system.
pub struct Tree(Vec<u8>);

fn cut() -> io::Error {
    wrong("its list of systems is cut off or says of itself what is not so")
}

fn stored(bytes: &[u8], at: usize) -> Option<Stored> {
    let first = u64_at(bytes, at)?;
    Some(Stored {
        len: first & 0xFF_FFFF_FFFF_FFFF,
        marks: (first >> 56) as u8,
        at: u64_at(bytes, at + 8)?,
        whole: u64_at(bytes, at + 16)?,
    })
}

impl<B: Bytes> Installed<B> {
    pub fn read(bytes: B) -> io::Result<Self> {
        let header = bytes.take(0, HEADER)?;
        if !header.starts_with(MAGIC) {
            return Err(cut());
        }
        let word = |at: usize| u32_at(&header, at).ok_or_else(cut);
        if word(16)? & LZX == 0 || word(20)? as usize != lzx::CHUNK || word(40)? != 0x1_0001 {
            return Err(wrong(
                "its systems are packed in a way that is not read here: get the image from its maker's page",
            ));
        }
        let lists = stored(&header, 48)
            .zip(stored(&header, 72))
            .ok_or_else(cut)?;
        let mut found = Self {
            bytes,
            editions: Vec::new(),
            files: HashMap::new(),
            trees: Vec::new(),
        };
        let list = found.unpacked(&lists.0)?;
        for entry in list.chunks_exact(50) {
            let one = stored(entry, 0).ok_or_else(cut)?;
            let sum: Sum = array(entry, 30).ok_or_else(cut)?;
            if one.marks & IS_TREE != 0 {
                found.trees.push((sum, one));
            } else {
                found.files.insert(sum, one);
            }
        }
        found.editions = editions(&wide(&found.unpacked(&lists.1)?));
        Ok(found)
    }

    fn unpacked(&self, stored: &Stored) -> io::Result<Vec<u8>> {
        if stored.whole > LONGEST || stored.len > LONGEST {
            return Err(wrong("a file in it is longer than any that a start needs"));
        }
        if stored.marks & IS_OTHERWISE != 0 {
            return Err(wrong(
                "a file in it is packed in a way that is not read here",
            ));
        }
        let (whole, len) = (stored.whole as usize, stored.len as usize);
        if stored.marks & IS_PACKED == 0 {
            return self.bytes.take(stored.at, whole);
        }
        // Where each part but the first begins, behind this list. The parts are of one length unpacked.
        let parts = whole.div_ceil(lzx::CHUNK);
        let list = parts.saturating_sub(1) * 4;
        // Not more than what is there is taken for it.
        let packed = self.bytes.take(stored.at, len)?;
        let places = part(&packed, 0, list).ok_or_else(cut)?;
        let unpack = |index: usize, into: &mut [u8]| {
            let begins = match index {
                0 => 0,
                _ => place(places, (index - 1) * 4).ok_or_else(cut)?,
            };
            let ends = place(places, index * 4).unwrap_or(len - list);
            let count = ends.checked_sub(begins).ok_or_else(cut)?;
            let from = part(&packed[list..], begins, count).ok_or_else(cut)?;
            if from.len() == into.len() {
                // It could not be made shorter.
                into.copy_from_slice(from);
            } else {
                into.copy_from_slice(&lzx::unpack(from, into.len()).ok_or_else(cut)?);
            }
            Ok(())
        };
        let mut all = vec![0; whole];
        // Every part stands for itself, so a long file is unpacked by as many processors as there are.
        let several = std::thread::available_parallelism().map_or(1, usize::from);
        let several = several.min(parts / EACH).max(1);
        let each = parts.div_ceil(several).max(1);
        std::thread::scope(|threads| {
            let some = all.chunks_mut(each * lzx::CHUNK).enumerate();
            let some = some.map(|(first, some)| {
                let unpack = &unpack;
                move || {
                    let mut ones = some.chunks_mut(lzx::CHUNK).enumerate();
                    ones.try_for_each(|(index, one)| unpack(first * each + index, one))
                }
            });
            if several == 1 {
                return some.into_iter().try_for_each(|mut does| does());
            }
            let running: Vec<_> = some.map(|does| threads.spawn(does)).collect();
            let done = running.into_iter().map(|one| {
                let done = one.join();
                done.unwrap_or_else(|why| std::panic::resume_unwind(why))
            });
            done.collect::<io::Result<()>>()
        })?;
        Ok(all)
    }

    /// `stored` unpacked, which has to be what `sum` says.
    fn checked(&self, sum: &Sum, stored: &Stored) -> io::Result<Vec<u8>> {
        let bytes = self.unpacked(stored)?;
        if Sha1::digest(&bytes)[..] != sum[..] {
            return Err(wrong(
                "a file in it is not what it was: its download did not go well",
            ));
        }
        Ok(bytes)
    }

    /// The folders of the edition `index`.
    pub fn tree(&self, index: usize) -> io::Result<Tree> {
        // They are in the order of their numbers, which begin at 1.
        let tree =
            (self.editions.get(index)).and_then(|one| self.trees.get(one.index.checked_sub(1)?));
        let (sum, tree) = tree.ok_or_else(cut)?;
        self.checked(sum, tree).map(Tree)
    }

    /// The file that is known by `sum`. All zeros is an empty one.
    pub fn file(&self, sum: &Sum) -> io::Result<Vec<u8>> {
        if *sum == [0; 20] {
            return Ok(Vec::new());
        }
        let stored = self.files.get(sum).ok_or_else(cut)?;
        self.checked(sum, stored)
    }
}

/// The editions of the list `xml`, whose form is always the same.
fn editions(xml: &str) -> Vec<Edition> {
    let between = |text: &str, first: &str, last: &str| {
        let from = text.find(first)? + first.len();
        let len = text[from..].find(last)?;
        Some(text[from..from + len].to_owned())
    };
    let images = xml.split("<IMAGE INDEX=\"").skip(1);
    images
        .filter_map(|image| {
            Some(Edition {
                index: image.split('"').next()?.parse().ok()?,
                id: between(image, "<EDITIONID>", "</EDITIONID>")?,
                name: between(image, "<NAME>", "</NAME>").unwrap_or_default(),
            })
        })
        .collect()
}

/// An entry of a folder.
struct Entry<'a> {
    is_folder: bool,
    /// Where the list of what is in it begins.
    below: usize,
    sum: Sum,
    name: &'a [u8],
    /// Where the next entry begins.
    next: usize,
}

impl Tree {
    /// The entry at `at`. `None` inside is the end of a folder.
    fn entry(&self, at: usize) -> Option<Option<Entry<'_>>> {
        const FOLDER: u32 = 0x10;
        let bytes = &self.0;
        let len = usize::try_from(u64_at(bytes, at)?).ok()?;
        if len <= 8 {
            return Some(None);
        }
        let own = part(bytes, at, len)?;
        let mut sum: Sum = array(own, 64)?;
        let name = part(own, 102, u16_at(own, 100)?.into())?;
        let mut next = at.checked_add(len)?.next_multiple_of(8);
        // Behind it is what else the file has beside its bytes. Where there is any, the bytes may be told
        // of there, as what has no name.
        for _ in 0..u16_at(own, 96)? {
            let len = usize::try_from(u64_at(bytes, next)?).ok()?;
            let one = part(bytes, next, len)?;
            if u16_at(one, 36)? == 0 && sum == [0; 20] {
                sum = array(one, 16)?;
            }
            next = next.checked_add(len.max(8))?.next_multiple_of(8);
        }
        Some(Some(Entry {
            is_folder: u32_at(own, 8)? & FOLDER != 0,
            below: usize::try_from(u64_at(own, 16)?).ok()?,
            sum,
            name,
            next,
        }))
    }

    fn walk(&self, path: &[&str]) -> Option<Option<Sum>> {
        // The rules of who may use what come first, by their length.
        let root = place(&self.0, 0)?.max(8).next_multiple_of(8);
        let mut at = self.entry(root)??.below;
        let (last, folders) = path.split_last()?;
        for name in folders {
            match self.named(at, name)? {
                Some(entry) if entry.is_folder => at = entry.below,
                _ => return Some(None),
            }
        }
        let found = self.named(at, last)?.filter(|entry| !entry.is_folder);
        Some(found.map(|entry| entry.sum))
    }

    fn named(&self, mut at: usize, name: &str) -> Option<Option<Entry<'_>>> {
        if at == 0 {
            // An empty folder has no list.
            return Some(None);
        }
        while let Some(entry) = self.entry(at)? {
            if wide(entry.name).eq_ignore_ascii_case(name) {
                return Some(Some(entry));
            }
            at = entry.next;
        }
        Some(None)
    }

    /// The names of what is in the folder at `path`, and what each file is known by.
    #[cfg(test)]
    pub fn list(&self, path: &[&str]) -> io::Result<Vec<(String, Option<Sum>)>> {
        let list = || {
            let root = place(&self.0, 0)?.max(8).next_multiple_of(8);
            let mut at = self.entry(root)??.below;
            for name in path {
                at = self.named(at, name)??.below;
            }
            let mut all = Vec::new();
            while let Some(entry) = self.entry(at)? {
                all.push((wide(entry.name), (!entry.is_folder).then_some(entry.sum)));
                at = entry.next;
            }
            Some(all)
        };
        list().ok_or_else(cut)
    }

    /// What the file at `path` is known by. `None` when there is none.
    pub fn find(&self, path: &[&str]) -> io::Result<Option<Sum>> {
        self.walk(path).ok_or_else(cut)
    }
}

/// Kept for the tests, which make such a file.
#[cfg(test)]
pub(super) const TEST_MARKS: (u32, u8, u8) = (LZX, IS_TREE, IS_PACKED);
