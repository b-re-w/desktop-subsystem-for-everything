//! A disk of the form that DVDs have (UDF, ECMA-167), as far as the images of a system use it: one stretch
//! of the disk with the files, and each file in some stretches of that.

use std::collections::VecDeque;
use std::io;

use dsw_nt::bytes::{part, place, u16_at, u32_at, u64_at};

use super::{wrong, Bytes};

/// The size of a sector, which is that of a block here too.
const SECTOR: u64 = 2048;
/// Where the disk says where its description is.
const ANCHOR: u64 = 256;

// What a sector says it is.
const IS_ANCHOR: u16 = 2;
const IS_PARTITION: u16 = 5;
const IS_VOLUME: u16 = 6;
const IS_END: u16 = 8;
const IS_FILES: u16 = 256;
const IS_NAME: u16 = 257;
const IS_FILE: u16 = 261;
const IS_LONGER_FILE: u16 = 266;

/// The most sectors that a description and a file's own sector are read for.
const MOST_DESCRIBED: u64 = 256;
/// The longest folder.
const LONGEST_FOLDER: u64 = 16 << 20;

fn cut() -> io::Error {
    wrong("its disk is cut off or says of itself what is not so")
}

/// The description of a disk.
pub struct Disk {
    /// The sector that its files are counted from.
    first: u64,
    /// The first folder's own sector.
    root: u64,
}

/// A file: how long it is, and where its bytes are, one stretch after the other. Nothing is at a stretch
/// without a place, which reads as zeros.
pub struct File {
    len: u64,
    parts: Vec<(Option<u64>, u64)>,
    is_folder: bool,
}

/// A file with the disk it is on.
pub struct Stretches<B> {
    bytes: B,
    file: File,
}

impl File {
    pub fn of<B>(self, bytes: B) -> Stretches<B> {
        Stretches { bytes, file: self }
    }

    fn read(&self, bytes: &dyn Bytes, at: u64, into: &mut [u8]) -> io::Result<()> {
        let end = at.checked_add(into.len() as u64);
        if end.is_none_or(|end| end > self.len) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let (mut begins, mut done) = (0, 0);
        for (place, len) in &self.parts {
            let here = at + done as u64;
            if done < into.len() && here < begins + len {
                let inside = here - begins;
                let count = (len - inside).min((into.len() - done) as u64) as usize;
                let into = &mut into[done..done + count];
                match place {
                    Some(place) => bytes.read(place + inside, into)?,
                    None => into.fill(0),
                }
                done += count;
            }
            begins += len;
        }
        if done == into.len() {
            Ok(())
        } else {
            Err(cut())
        }
    }
}

impl<B: Bytes> Bytes for Stretches<B> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        self.file.read(&self.bytes, at, into)
    }
}

/// The sector `at`, which has to say that it is one of `kinds`.
fn sector(bytes: &dyn Bytes, at: u64, kinds: &[u16]) -> io::Result<Vec<u8>> {
    let at = at.checked_mul(SECTOR).ok_or_else(cut)?;
    let sector = bytes.take(at, SECTOR as usize)?;
    match u16_at(&sector, 0) {
        Some(kind) if kinds.contains(&kind) => Ok(sector),
        _ => Err(cut()),
    }
}

impl Disk {
    pub fn read(bytes: &dyn Bytes) -> io::Result<Disk> {
        let anchor = sector(bytes, ANCHOR, &[IS_ANCHOR])
            .map_err(|_| wrong("it is no image of a disk (ISO), or its download did not end"))?;
        let word = |sector: &[u8], at: usize| u32_at(sector, at).map(u64::from).ok_or_else(cut);
        let (len, at) = (word(&anchor, 16)?, word(&anchor, 20)?);
        let (mut first, mut files) = (None, None);
        for index in 0..(len / SECTOR).min(MOST_DESCRIBED) {
            let sector = bytes.take((at + index) * SECTOR, SECTOR as usize)?;
            match u16_at(&sector, 0) {
                Some(IS_PARTITION) => first = Some(word(&sector, 188)?),
                Some(IS_VOLUME) => {
                    // One map, of the plain kind: what is counted is the partition's own sectors.
                    let is_plain = u32_at(&sector, 268) == Some(1) && sector[440] == 1;
                    if word(&sector, 212)? != SECTOR || !is_plain {
                        return Err(wrong("its disk is of a form unknown here"));
                    }
                    files = Some(word(&sector, 252)?);
                }
                Some(IS_END) => break,
                _ => {}
            }
        }
        let (first, files) = first.zip(files).ok_or_else(cut)?;
        let files = sector(bytes, first + files, &[IS_FILES])?;
        Ok(Disk {
            first,
            root: word(&files, 404)?,
        })
    }

    /// The file or folder whose own sector is `at`.
    fn file(&self, bytes: &dyn Bytes, at: u64) -> io::Result<File> {
        let start = (self.first + at) * SECTOR;
        let own = sector(bytes, self.first + at, &[IS_FILE, IS_LONGER_FILE])?;
        let lists = if u16_at(&own, 0) == Some(IS_FILE) {
            168
        } else {
            208
        };
        let word = |at: usize| place(&own, at).ok_or_else(cut);
        let (extra, len) = (word(lists)?, word(lists + 4)?);
        let from = (lists + 8).checked_add(extra).ok_or_else(cut)?;
        let list = part(&own, from, len).ok_or_else(cut)?;
        let whole = u64_at(&own, 56).ok_or_else(cut)?;
        let mut parts = Vec::new();
        let entry = match own[34] & 7 {
            0 => 8,
            1 => 16,
            // The bytes themselves are where the list would be.
            3 => {
                parts.push((Some(start + from as u64), len as u64));
                0
            }
            _ => return Err(wrong("a file of its disk is of a form unknown here")),
        };
        let mut left = whole;
        for one in list.chunks_exact(entry.max(1)).filter(|_| entry != 0) {
            let (len, at) = (u32_at(one, 0), u32_at(one, 4));
            let (len, at) = len.zip(at).ok_or_else(cut)?;
            let (kind, len) = (len >> 30, u64::from(len & 0x3FFF_FFFF));
            if len == 0 {
                break;
            }
            // A list that goes on elsewhere, which no file of so few parts needs.
            if kind == 3 {
                return Err(wrong(
                    "a file of its disk is in more parts than are read here",
                ));
            }
            let place = (kind == 0).then(|| (self.first + u64::from(at)) * SECTOR);
            let len = len.min(left);
            left -= len;
            parts.push((place, len));
        }
        Ok(File {
            len: whole,
            parts,
            is_folder: own[27] == 4,
        })
    }

    /// The file at `path`, names one below the other, in whichever case. `None` when there is none.
    pub fn find(&self, bytes: &dyn Bytes, path: &[&str]) -> io::Result<Option<File>> {
        let mut found = self.file(bytes, self.root)?;
        let mut names: VecDeque<&str> = path.iter().copied().collect();
        while let Some(name) = names.pop_front() {
            if !found.is_folder || found.len > LONGEST_FOLDER {
                return Ok(None);
            }
            let mut folder = vec![0; found.len as usize];
            found.read(bytes, 0, &mut folder)?;
            let Some(at) = named(&folder, name).ok_or_else(cut)? else {
                return Ok(None);
            };
            found = self.file(bytes, at)?;
        }
        Ok((!found.is_folder).then_some(found))
    }
}

/// Where the own sector is of what is called `name` in `folder`. The outer `None` is of a wrong folder.
fn named(folder: &[u8], name: &str) -> Option<Option<u64>> {
    let mut at = 0;
    while at < folder.len() {
        if u16_at(folder, at)? != IS_NAME {
            return None;
        }
        let head = part(folder, at, 38)?;
        let (marks, len) = (head[18], usize::from(head[19]));
        let extra = usize::from(u16_at(head, 36)?);
        let own = part(folder, at + 38 + extra, len)?;
        // One that was removed, or the folder above.
        let is_one = marks & 0b1100 == 0;
        if is_one && spelled(own).is_some_and(|own| own.eq_ignore_ascii_case(name)) {
            return Some(Some(u32_at(head, 24)?.into()));
        }
        at += (38 + extra + len).next_multiple_of(4);
    }
    Some(None)
}

/// A name, whose first byte says whether its units are of 8 or 16 bits.
fn spelled(name: &[u8]) -> Option<String> {
    let (kind, units) = name.split_first()?;
    match kind {
        8 => Some(units.iter().copied().map(char::from).collect()),
        16 => {
            let units = units.chunks_exact(2);
            let units = units.map(|two| u16::from_be_bytes([two[0], two[1]]));
            char::decode_utf16(units).collect::<Result<_, _>>().ok()
        }
        _ => None,
    }
}
