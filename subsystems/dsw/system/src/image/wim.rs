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
pub type Sum = [u8; 20];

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

impl<B: Bytes> Installed<B> {
    /// How long the file is that is known by `sum`.
    pub fn len(&self, sum: &Sum) -> io::Result<u64> {
        if *sum == [0; 20] {
            return Ok(0);
        }
        self.files
            .get(sum)
            .map(|stored| stored.whole)
            .ok_or_else(cut)
    }

    /// Fills `into` with what that file has at `at`. Only the parts of it that have these bytes are read and unpacked, so
    /// nothing compares them with the sum, which is one of the whole file: that is for whoever looked at the whole image.
    pub fn read_at(&self, sum: &Sum, at: u64, into: &mut [u8]) -> io::Result<()> {
        if into.is_empty() {
            return Ok(());
        }
        let stored = self.files.get(sum).ok_or_else(cut)?;
        let end = at.checked_add(into.len() as u64);
        let end = end.filter(|end| *end <= stored.whole);
        let end = end.ok_or(io::ErrorKind::UnexpectedEof)?;
        if stored.marks & IS_OTHERWISE != 0 || stored.whole > LONGEST {
            return Err(wrong(
                "a file in it is packed in a way that is not read here",
            ));
        }
        if stored.marks & IS_PACKED == 0 {
            return self.bytes.read(stored.at + at, into);
        }
        const CHUNK: u64 = lzx::CHUNK as u64;
        let parts = stored.whole.div_ceil(CHUNK);
        let list = (parts - 1) * 4;
        let (first, last) = (at / CHUNK, (end - 1) / CHUNK);
        // Where the first of them begins and where each ends, behind the list. The first part of all and the end of the
        // last are not in it.
        let (from, to) = (first.saturating_sub(1), (last + 1).min(parts - 1));
        let places = self
            .bytes
            .take(stored.at + from * 4, ((to - from) * 4) as usize)?;
        let whole = stored.len.checked_sub(list).ok_or_else(cut)?;
        let begins = |part: u64| match part {
            0 => Some(0),
            part if part == parts => Some(whole),
            part => place(&places, ((part - 1 - from) * 4) as usize).map(|at| at as u64),
        };
        let (begin, behind) = (begins(first), begins(last + 1));
        let (begin, behind) = begin.zip(behind).ok_or_else(cut)?;
        let len = behind.checked_sub(begin).filter(|_| behind <= whole);
        let len = len.filter(|len| *len <= (last - first + 1) * CHUNK);
        let packed = (self.bytes).take(stored.at + list + begin, len.ok_or_else(cut)? as usize)?;
        for index in first..=last {
            let (one, next) = begins(index).zip(begins(index + 1)).ok_or_else(cut)?;
            let count = next.checked_sub(one).ok_or_else(cut)? as usize;
            let from = one.checked_sub(begin).ok_or_else(cut)? as usize;
            let from = part(&packed, from, count).ok_or_else(cut)?;
            let starts = index * CHUNK;
            let len = (stored.whole - starts).min(CHUNK) as usize;
            let unpacked;
            let bytes = match from.len() == len {
                // It could not be made shorter.
                true => from,
                false => {
                    unpacked = lzx::unpack(from, len).ok_or_else(cut)?;
                    &unpacked
                }
            };
            let (low, high) = (at.max(starts), end.min(starts + len as u64));
            into[(low - at) as usize..(high - at) as usize]
                .copy_from_slice(&bytes[(low - starts) as usize..(high - starts) as usize]);
        }
        Ok(())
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

/// A file or a folder of a system, as the tree tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// The folder that it is in, by its place among all that are told of.
    pub folder: usize,
    pub name: String,
    pub is_folder: bool,
    /// What Windows calls its attributes.
    pub attributes: u32,
    /// Which one of [`Tree::rights`] it has.
    pub rights: Option<u32>,
    /// When it was made, last read and last written.
    pub times: [u64; 3],
    pub sum: Sum,
    /// What the other names of the same file have as well. 0 for one with a single name.
    pub link: u64,
}

impl Tree {
    /// Who may do what: the descriptors of Windows, each in one piece.
    pub fn rights(&self) -> io::Result<Vec<Vec<u8>>> {
        let all = || {
            let (len, count) = (place(&self.0, 0)?, place(&self.0, 4)?);
            let lens = part(&self.0, 8, count.checked_mul(8)?)?;
            let mut at = 8 + lens.len();
            let mut all = Vec::with_capacity(count);
            for one in lens.chunks_exact(8) {
                let one = usize::try_from(u64_at(one, 0)?).ok()?;
                all.push(part(&self.0, at, one)?.to_vec());
                at += one;
            }
            (at <= len.max(8)).then_some(all)
        };
        all().ok_or_else(cut)
    }

    /// Everything that the system has, each folder before what is in it. The first is the top folder, which has no name.
    pub fn all(&self) -> io::Result<Vec<Told>> {
        /// The shortest entry there is. No tree has more of them than it has room for.
        const SHORTEST: usize = 104;
        let all = || {
            let root = place(&self.0, 0)?.max(8).next_multiple_of(8);
            let (top, below) = self.told(root, 0)??;
            let mut all = vec![top];
            let mut waiting = vec![(0, below)];
            while let Some((folder, mut at)) = waiting.pop() {
                // An empty folder has no list.
                while at != 0 {
                    let Some((told, below)) = self.told(at, folder)? else {
                        break;
                    };
                    at = self.entry(at)??.next;
                    if told.is_folder {
                        waiting.push((all.len(), below));
                    }
                    all.push(told);
                    if all.len() > self.0.len() / SHORTEST {
                        // A list that leads back to itself.
                        return None;
                    }
                }
            }
            Some(all)
        };
        all().ok_or_else(cut)
    }

    /// The entry at `at`, and where the list of what is in it begins. `None` inside is the end of a folder.
    fn told(&self, at: usize, folder: usize) -> Option<Option<(Told, usize)>> {
        let Some(entry) = self.entry(at)? else {
            return Some(None);
        };
        let own = &self.0[at..];
        let times = [40, 48, 56].map(|at| u64_at(own, at).unwrap_or(0));
        // All ones is none.
        let rights = u32_at(own, 12)?;
        let told = Told {
            folder,
            name: wide(entry.name),
            is_folder: entry.is_folder,
            attributes: u32_at(own, 8)?,
            rights: (rights != u32::MAX).then_some(rights),
            times,
            sum: entry.sum,
            link: u64_at(own, 88)?,
        };
        Some(Some((told, entry.below)))
    }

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
