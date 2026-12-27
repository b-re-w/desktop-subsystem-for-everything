//! A file of the volume as it is now, with what a guest wrote: for what a start has to know before there is a file system
//! that reads it. It is found by its record, which stays the same as long as the file exists.

use std::io;

use dsx_files::bytes::Bytes;

use crate::attribute::RECORD;
use crate::{CLUSTER, SECTOR};

const DATA: usize = 0x80;
const MORE_ELSEWHERE: usize = 0x20;

/// Where a file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub len: u64,
    /// How much of it was ever written. What is behind that reads as zeros, whatever is there.
    pub written: u64,
    held: Held,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Held {
    /// A short one is in the record itself.
    Here(Vec<u8>),
    /// Its stretches, each with where it begins on the volume, and its length. One without a beginning is all zeros.
    There(Vec<(Option<u64>, u64)>),
}

fn cut() -> io::Error {
    wrong("the record of the file says of itself what is not so")
}

fn wrong(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> io::Result<u64> {
    let found = at.checked_add(N).and_then(|end| bytes.get(at..end));
    let found = found.ok_or_else(cut)?;
    let mut word = [0; 8];
    word[..N].copy_from_slice(found);
    Ok(u64::from_le_bytes(word))
}

fn half(bytes: &[u8], at: usize) -> io::Result<usize> {
    number::<2>(bytes, at).map(|it| it as usize)
}

/// Puts back what the ends of the sectors had.
fn opened(record: &mut [u8]) -> io::Result<()> {
    let (list, count) = (half(record, 4)?, half(record, 6)?);
    if !record.starts_with(b"FILE") || count != record.len() / SECTOR as usize + 1 {
        return Err(cut());
    }
    let mark = half(record, list)?;
    for sector in 1..count {
        let end = sector * SECTOR as usize - 2;
        if half(record, end)? != mark {
            return Err(wrong("the record of the file was not written to its end"));
        }
        let had = (half(record, list + sector * 2)? as u16).to_le_bytes();
        record[end..end + 2].copy_from_slice(&had);
    }
    Ok(())
}

/// The stretches that `list` tells of.
fn stretches(list: &[u8]) -> io::Result<Vec<(Option<u64>, u64)>> {
    let (mut all, mut at, mut cluster) = (Vec::new(), 0, 0i64);
    let signed = |at: usize, len: usize| -> io::Result<i64> {
        let bytes = list.get(at..at + len).filter(|_| (1..=8).contains(&len));
        let bytes = bytes.ok_or_else(cut)?;
        let mut word = [if bytes[len - 1] >> 7 == 1 { 0xFF } else { 0 }; 8];
        word[..len].copy_from_slice(bytes);
        Ok(i64::from_le_bytes(word))
    };
    loop {
        let head = *list.get(at).ok_or_else(cut)?;
        if head == 0 {
            return Ok(all);
        }
        let [long, far] = [head & 15, head >> 4].map(usize::from);
        let count = u64::try_from(signed(at + 1, long)?).map_err(|_| cut())?;
        let begins = match far {
            0 => None,
            far => {
                cluster = cluster.wrapping_add(signed(at + 1 + long, far)?);
                let at = u64::try_from(cluster).ok();
                Some(at.and_then(|at| at.checked_mul(CLUSTER)).ok_or_else(cut)?)
            }
        };
        all.push((begins, count.checked_mul(CLUSTER).ok_or_else(cut)?));
        at += 1 + long + far;
    }
}

impl Place {
    /// Where the file is whose record is at `at` of `volume`, and which is the `sequence`th one that has it. `None` when
    /// the record is another one's by now.
    pub fn read(volume: &dyn Bytes, at: u64, sequence: u16) -> io::Result<Option<Place>> {
        const IN_USE: usize = 1;
        let mut record = volume.take(at, RECORD)?;
        opened(&mut record)?;
        if half(&record, 0x16)? & IN_USE == 0 || half(&record, 0x10)? != usize::from(sequence) {
            return Ok(None);
        }
        let mut at = half(&record, 0x14)?;
        let mut is_elsewhere = false;
        loop {
            let kind = number::<4>(&record, at)? as usize;
            if kind > DATA {
                return Err(match is_elsewhere {
                    true => {
                        wrong("the file is in so many parts that its record does not say where")
                    }
                    false => cut(),
                });
            }
            let len = number::<4>(&record, at + 4)? as usize;
            let one = at.checked_add(len).and_then(|end| record.get(at..end));
            let one = one.filter(|_| len >= 0x18).ok_or_else(cut)?;
            is_elsewhere |= kind == MORE_ELSEWHERE;
            // Its bytes are the ones without a name.
            if kind != DATA || one[9] != 0 {
                at += len;
                continue;
            }
            if is_elsewhere {
                return Err(wrong(
                    "the file is in so many parts that its record does not say where",
                ));
            }
            if one[8] == 0 {
                let from = half(one, 0x14)?;
                let len = number::<4>(one, 0x10)?;
                let bytes = one.get(from..from + len as usize).ok_or_else(cut)?;
                return Ok(Some(Place {
                    len,
                    written: len,
                    held: Held::Here(bytes.to_vec()),
                }));
            }
            // Packed or hidden ones are read in another way.
            if number::<2>(one, 0x0C)? != 0 {
                return Err(wrong("the file is kept in a way that is not read here"));
            }
            let list = one.get(half(one, 0x20)?..).ok_or_else(cut)?;
            return Ok(Some(Place {
                len: number::<8>(one, 0x30)?,
                written: number::<8>(one, 0x38)?,
                held: Held::There(stretches(list)?),
            }));
        }
    }

    /// Whether as much as `len` bytes can be written in its place, which only its file system makes longer.
    pub fn has_room(&self, len: u64) -> bool {
        match &self.held {
            Held::Here(_) => false,
            Held::There(all) => len <= self.written && all.iter().all(|(at, _)| at.is_some()),
        }
    }

    /// Each part of its first `len` bytes: where it is on the volume, from where on in the file, and how long.
    pub fn parts(&self, len: u64) -> Vec<(Option<u64>, u64, u64)> {
        let Held::There(all) = &self.held else {
            return Vec::new();
        };
        let mut from = 0;
        let parts = all.iter().map_while(|(at, long)| {
            let part = (*at, from, (*long).min(len.checked_sub(from)?));
            from += part.2;
            (part.2 > 0).then_some(part)
        });
        parts.collect()
    }

    /// All that the file holds.
    pub fn bytes(&self, volume: &dyn Bytes) -> io::Result<Vec<u8>> {
        /// Nothing that a start reads is longer.
        const LONGEST: u64 = 1 << 31;
        if let Held::Here(bytes) = &self.held {
            return Ok(bytes.clone());
        }
        if self.len > LONGEST {
            return Err(wrong("the file is longer than any that a start needs"));
        }
        let mut all = vec![0; self.len as usize];
        for (at, from, long) in self.parts(self.len.min(self.written)) {
            if let Some(at) = at {
                volume.read(at, &mut all[from as usize..][..long as usize])?;
            }
        }
        Ok(all)
    }
}
