//! What a record of a file is made of: attributes, each with its kind, and its value or where that is on the volume.

use crate::{units, CLUSTER};

pub const TIMES: u32 = 0x10;
pub const LIST: u32 = 0x20;
pub const NAME: u32 = 0x30;
pub const VOLUME_NAME: u32 = 0x60;
pub const VOLUME: u32 = 0x70;
pub const DATA: u32 = 0x80;
pub const ROOT: u32 = 0x90;
pub const BLOCKS: u32 = 0xA0;
pub const BITMAP: u32 = 0xB0;
pub const ABOUT_EXTENDED: u32 = 0xD0;
pub const EXTENDED: u32 = 0xE0;

/// How long a record is.
pub const RECORD: usize = 1024;
/// Where the first attribute is in one: behind the head, and the words that the ends of its sectors had.
const FIRST: usize = 0x38;
/// How much room the attributes of a record have, before the mark of their end.
pub const ROOM: usize = RECORD - FIRST - 8;

/// How long the head of a value in the record is, and of one that is elsewhere.
const HERE: usize = 0x18;
const ELSEWHERE: usize = 0x40;

/// An attribute, as it is in the record.
pub struct Attribute(Vec<u8>);

pub fn rounded(len: usize) -> usize {
    len.next_multiple_of(8)
}

/// How long an attribute with its value in the record is.
pub fn len_here(name: &str, len: usize) -> usize {
    rounded(HERE + rounded(name.encode_utf16().count() * 2) + len)
}

fn put(into: &mut [u8], at: usize, bytes: &[u8]) {
    into[at..at + bytes.len()].copy_from_slice(bytes);
}

impl Attribute {
    /// One whose value is in the record.
    pub fn here(kind: u32, name: &str, value: &[u8]) -> Attribute {
        let mut bytes = vec![0; len_here(name, value.len())];
        let at = HERE + rounded(name.encode_utf16().count() * 2);
        Self::head(&mut bytes, kind, name, HERE);
        put(&mut bytes, 0x10, &(value.len() as u32).to_le_bytes());
        put(&mut bytes, 0x14, &(at as u16).to_le_bytes());
        // Names are in the folder's list too.
        bytes[0x16] = u8::from(kind == NAME);
        put(&mut bytes, at, value);
        Attribute(bytes)
    }

    /// One whose `len` bytes are on the volume from the cluster `first` on. `None` for one that is nowhere, whose
    /// clusters are all empty.
    pub fn elsewhere(kind: u32, name: &str, first: Option<u64>, len: u64) -> Attribute {
        let clusters = len.div_ceil(CLUSTER);
        let name_len = rounded(name.encode_utf16().count() * 2);
        let runs = match clusters {
            0 => vec![0],
            _ => run(clusters, first),
        };
        let at = ELSEWHERE + name_len;
        let mut bytes = vec![0; rounded(at + runs.len())];
        Self::head(&mut bytes, kind, name, ELSEWHERE);
        bytes[8] = 1;
        put(&mut bytes, 0x18, &clusters.wrapping_sub(1).to_le_bytes());
        put(&mut bytes, 0x20, &(at as u16).to_le_bytes());
        let there = if first.is_some() { len } else { 0 };
        for (at, word) in [(0x28, clusters * CLUSTER), (0x30, len), (0x38, there)] {
            put(&mut bytes, at, &word.to_le_bytes());
        }
        put(&mut bytes, at, &runs);
        Attribute(bytes)
    }

    fn head(bytes: &mut [u8], kind: u32, name: &str, name_at: usize) {
        let len = bytes.len() as u32;
        put(bytes, 0, &kind.to_le_bytes());
        put(bytes, 4, &len.to_le_bytes());
        bytes[9] = name.encode_utf16().count() as u8;
        put(bytes, 0xA, &(name_at as u16).to_le_bytes());
        put(bytes, name_at, &units(name).collect::<Vec<_>>());
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// Where a stretch of `clusters` is: how many bytes the two numbers have, and those.
fn run(clusters: u64, first: Option<u64>) -> Vec<u8> {
    // Both are read with a sign.
    let short = |number: u64| {
        let len = (1..8).find(|len| number < 1 << (len * 8 - 1)).unwrap_or(8);
        number.to_le_bytes()[..len].to_vec()
    };
    let (len, first) = (short(clusters), first.map(short).unwrap_or_default());
    let mut run = vec![(first.len() << 4 | len.len()) as u8];
    run.extend(len);
    run.extend(first);
    run.push(0);
    run
}

/// What the head of a record says.
pub struct Head {
    pub number: u32,
    /// How often the record was given to another file. What names it says this too.
    pub sequence: u16,
    pub names: u16,
    pub flags: u16,
    /// What the record is a further part of.
    pub base: u64,
}

/// The record with `attributes`, which are in their order and have room there.
pub fn record(head: &Head, attributes: &[Attribute]) -> [u8; RECORD] {
    let mut bytes = [0; RECORD];
    put(&mut bytes, 0, b"FILE");
    put(&mut bytes, 4, &0x30u16.to_le_bytes());
    put(&mut bytes, 6, &3u16.to_le_bytes());
    let halves = [head.sequence, head.names, FIRST as u16, head.flags];
    for (index, half) in halves.into_iter().enumerate() {
        put(&mut bytes, 0x10 + index * 2, &half.to_le_bytes());
    }
    put(&mut bytes, 0x1C, &(RECORD as u32).to_le_bytes());
    put(&mut bytes, 0x20, &head.base.to_le_bytes());
    put(&mut bytes, 0x28, &(attributes.len() as u16).to_le_bytes());
    put(&mut bytes, 0x2C, &head.number.to_le_bytes());
    let mut at = FIRST;
    for (number, one) in attributes.iter().enumerate() {
        put(&mut bytes, at, &one.0);
        put(&mut bytes, at + 0xE, &(number as u16).to_le_bytes());
        at += one.len();
    }
    put(&mut bytes, at, &u32::MAX.to_le_bytes());
    put(&mut bytes, 0x18, &(at as u32 + 8).to_le_bytes());
    seal(&mut bytes, 0x30);
    bytes
}

/// Puts a number at the end of each sector, and what was there into the words at `at`: whoever reads the sectors sees by
/// it that all of them were written.
pub fn seal(bytes: &mut [u8], at: usize) {
    const NUMBER: [u8; 2] = [1, 0];
    put(bytes, at, &NUMBER);
    for sector in 0..bytes.len() / 512 {
        let end = sector * 512 + 510;
        let had = [bytes[end], bytes[end + 1]];
        put(bytes, at + 2 + sector * 2, &had);
        put(bytes, end, &NUMBER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr8_a_stretch_is_told_in_as_few_bytes_as_its_numbers_need() {
        assert_eq!(run(0x18, Some(0x5634)), [0x21, 0x18, 0x34, 0x56, 0]);
        // One whose highest bit is set would be read as a negative number.
        assert_eq!(run(0x80, Some(0x80)), [0x22, 0x80, 0, 0x80, 0, 0]);
        assert_eq!(run(5, None), [1, 5, 0]);
    }
}
