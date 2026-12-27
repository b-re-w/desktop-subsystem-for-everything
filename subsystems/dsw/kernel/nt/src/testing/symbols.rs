//! A file of symbols of the tests' own.

use crate::symbols::MAGIC;

/// Which build it belongs to.
pub const ID: [u8; 16] = [7; 16];

fn filled(mut bytes: Vec<u8>, over: usize) -> Vec<u8> {
    while bytes.len() % 4 != over {
        let left = (over + 4 - bytes.len() % 4) % 4;
        bytes.push(0xF0 | left as u8);
    }
    bytes
}

/// A type of the file. Its length and its kind are four bytes together.
fn record(kind: u16, body: &[u8]) -> Vec<u8> {
    let bytes = filled([&kind.to_le_bytes()[..], body].concat(), 2);
    [&(bytes.len() as u16).to_le_bytes()[..], &bytes].concat()
}

/// A number, as long as it needs to be.
fn number(number: u32) -> Vec<u8> {
    match u16::try_from(number) {
        Ok(short @ 0..0x8000) => short.to_le_bytes().to_vec(),
        _ => [&0x8004u16.to_le_bytes()[..], &number.to_le_bytes()].concat(),
    }
}

/// A field that is an address.
pub fn member(at: u32, name: &str) -> Vec<u8> {
    member_of(0x603, at, name)
}

/// A field of the type `kind`.
pub fn member_of(kind: u32, at: u32, name: &str) -> Vec<u8> {
    let entry = [
        &0x150Du16.to_le_bytes()[..],
        &[3, 0],
        &kind.to_le_bytes(),
        &number(at),
        name.as_bytes(),
        &[0],
    ];
    filled(entry.concat(), 0)
}

pub fn enumeration(value: u32, name: &str) -> Vec<u8> {
    let entry = [
        &0x1502u16.to_le_bytes()[..],
        &[3, 0],
        &number(value),
        name.as_bytes(),
        &[0],
    ];
    filled(entry.concat(), 0)
}

/// The list goes on in type `list`.
pub fn more(list: u32) -> Vec<u8> {
    [&0x1404u16.to_le_bytes()[..], &[0, 0], &list.to_le_bytes()].concat()
}

pub fn fields(entries: &[Vec<u8>]) -> Vec<u8> {
    record(0x1203, &entries.concat())
}

pub fn structure(flags: u16, list: u32, len: u32, name: &str) -> Vec<u8> {
    let body = [
        &2u16.to_le_bytes()[..],
        &flags.to_le_bytes(),
        &list.to_le_bytes(),
        &[0; 8],
        &number(len),
        name.as_bytes(),
        &[0],
    ];
    record(0x1505, &body.concat())
}

pub fn numbers(list: u32, name: &str) -> Vec<u8> {
    let body = [
        &2u16.to_le_bytes()[..],
        &[0, 0],
        &0x74u32.to_le_bytes(),
        &list.to_le_bytes(),
        name.as_bytes(),
        &[0],
    ];
    record(0x1507, &body.concat())
}

/// A file of symbols with these types, the first of which is number 0x1000, in blocks of 512 bytes.
pub fn file(types: &[Vec<u8>]) -> Vec<u8> {
    const GRAIN: usize = 512;
    let records = types.concat();
    let mut stream = vec![0; 56];
    stream[4..8].copy_from_slice(&56u32.to_le_bytes());
    stream[8..12].copy_from_slice(&0x1000u32.to_le_bytes());
    stream[16..20].copy_from_slice(&(records.len() as u32).to_le_bytes());
    stream.extend(records);
    let about = [&[0; 12][..], &ID].concat();
    // The header, the map, the list of streams, what the file is, and the types, last block first.
    let count = stream.len().div_ceil(GRAIN);
    let mut list = vec![3u32, 0, about.len() as u32, stream.len() as u32, 3];
    list.extend((0..count).rev().map(|index| 4 + index as u32));
    assert!(list.len() * 4 <= GRAIN);
    let mut file = vec![0; (4 + count) * GRAIN];
    file[..MAGIC.len()].copy_from_slice(MAGIC);
    for (at, word) in [(32, 512), (44, list.len() as u32 * 4), (52, 1)] {
        file[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    file[GRAIN..GRAIN + 4].copy_from_slice(&2u32.to_le_bytes());
    for (index, word) in list.iter().enumerate() {
        file[2 * GRAIN + index * 4..][..4].copy_from_slice(&word.to_le_bytes());
    }
    file[3 * GRAIN..][..about.len()].copy_from_slice(&about);
    for (index, part) in stream.chunks(GRAIN).enumerate() {
        let block = 4 + (count - 1 - index);
        file[block * GRAIN..][..part.len()].copy_from_slice(part);
    }
    file
}
