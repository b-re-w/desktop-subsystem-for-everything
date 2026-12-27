//! The files of NTFS itself, which every volume has: what is always the same in them.
//!
//! They are as on a volume that Windows formats, but for these, which no reader asks about:
//!
//! - Files that hold the bookkeeping of transactions and of repairs, in the folder `$Extend`, are not there. Windows makes
//!   them when it first writes to a volume.
//! - All of them have the same rights, by number. Windows gives the oldest ones their rights in their own records, as
//!   volumes had it before there were numbers.
//! - Lists that fit are in the record, also the one of rights, which Windows has in a block.
//! - Records that were never used say that they are free. Windows leaves them empty.

use crate::{units, CLUSTER, SECTOR};

/// The number of each among the files of the volume. The records of the first twelve have the same number.
pub const RECORDS: usize = 0;
pub const MIRROR: usize = 1;
pub const LOG: usize = 2;
pub const VOLUME: usize = 3;
pub const DEFINITIONS: usize = 4;
pub const TOP: usize = 5;
pub const CLUSTERS: usize = 6;
pub const BOOT: usize = 7;
pub const BROKEN: usize = 8;
pub const RIGHTS: usize = 9;
pub const LETTERS: usize = 10;
pub const MORE: usize = 11;
pub const QUOTAS: usize = 12;
pub const IDS: usize = 13;
pub const LINKS: usize = 14;

pub const NAMES: [&str; 15] = [
    "$MFT", "$MFTMirr", "$LogFile", "$Volume", "$AttrDef", ".", "$Bitmap", "$Boot", "$BadClus",
    "$Secure", "$UpCase", "$Extend", "$Quota", "$ObjId", "$Reparse",
];

/// The folder that the last three are in, and where their records begin.
pub const IN_MORE: std::ops::Range<usize> = 12..15;
pub const RECORDS_OF_MORE: u32 = 24;
/// Records that are never given to a file, and that are in use all the same.
pub const KEPT: std::ops::Range<u32> = 12..16;
/// The first record of another file than these.
pub const FIRST: u32 = 64;

pub const HIDDEN_OF_SYSTEM: u32 = 6;

/// What Windows says of the file `index`. Those with lists that are of no folder say so.
pub fn attributes(index: usize) -> u32 {
    const WITH_LISTS: u32 = 0x2000_0000;
    match index == RIGHTS || IN_MORE.contains(&index) {
        true => HIDDEN_OF_SYSTEM | WITH_LISTS,
        false => HIDDEN_OF_SYSTEM,
    }
}

/// What is said of the table of large letters beside it: how long this is, and the sum of the table (a CRC of 64 bits, as
/// NVMe has it). The version of Windows that made the table would come behind, and there is none.
pub fn about_letters(letters: &[u8]) -> [u8; 32] {
    const TURNED: u64 = 0x9A6C_9329_AC4B_C9B5;
    let sum = letters.iter().fold(u64::MAX, |sum, byte| {
        (0..8).fold(sum ^ u64::from(*byte), |sum, _| {
            sum >> 1 ^ (TURNED & (sum & 1).wrapping_neg())
        })
    });
    let mut about = [0; 32];
    about[0] = 32;
    about[8..16].copy_from_slice(&(!sum).to_le_bytes());
    about
}

/// How long the log is. It is as after a format: every byte is 0xFF, and the file system begins one when it first writes.
pub const LOG_LEN: u64 = 64 << 20;
pub const BOOT_LEN: u64 = 2 * CLUSTER;
/// How many records there are a second time.
pub const MIRRORED: u32 = 4;

/// How many kinds of attributes are told of, and how long what is told of each is, with one that is empty at the end.
pub const DEFINITIONS_LEN: u64 = 16 * 160;

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Who may do what with these files: the system and its administrators read them, and nobody writes.
pub fn rights() -> Vec<u8> {
    const SYSTEM: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
    const ADMINISTRATORS: [u8; 16] = [1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0];
    const READ: u32 = 0x0012_0089;
    let allowed = |who: &[u8]| {
        let len = 8 + who.len() as u32;
        [words(&[len << 16, READ]), who.to_vec()].concat()
    };
    let list = [allowed(&SYSTEM), allowed(&ADMINISTRATORS)].concat();
    let len = 8 + list.len() as u32;
    let owner = 20 + len;
    // Its version, that it is in one piece and has a list, and where the owner, the group and the list are.
    let head = words(&[0x8004_0001, owner, owner + 16, 0, 20]);
    let list = [words(&[len << 16 | 2, 2]), list].concat();
    [head, list, ADMINISTRATORS.repeat(2)].concat()
}

/// Which kinds of attributes there are, how each may be, and how long: `$AttrDef`.
pub fn definitions() -> Vec<u8> {
    /// It is in an index, it may be elsewhere than in its record, and it is always in its record.
    const LISTED: u32 = 2;
    const IN_RECORD: u32 = 0x40;
    const ANYWHERE: u32 = 0x80;
    const NO_END: u64 = u64::MAX;
    let mut all = Vec::new();
    for (name, kind, flags, least, most) in [
        ("$STANDARD_INFORMATION", 0x10, IN_RECORD, 0x30, 0x48),
        ("$ATTRIBUTE_LIST", 0x20, ANYWHERE, 0, NO_END),
        ("$FILE_NAME", 0x30, IN_RECORD | LISTED, 0x44, 0x242),
        ("$OBJECT_ID", 0x40, IN_RECORD, 0, 0x100),
        ("$SECURITY_DESCRIPTOR", 0x50, ANYWHERE, 0, NO_END),
        ("$VOLUME_NAME", 0x60, IN_RECORD, 2, 0x100),
        ("$VOLUME_INFORMATION", 0x70, IN_RECORD, 0xC, 0xC),
        ("$DATA", 0x80, 0, 0, NO_END),
        ("$INDEX_ROOT", 0x90, IN_RECORD, 0, NO_END),
        ("$INDEX_ALLOCATION", 0xA0, ANYWHERE, 0, NO_END),
        ("$BITMAP", 0xB0, ANYWHERE, 0, NO_END),
        ("$REPARSE_POINT", 0xC0, ANYWHERE, 0, 0x4000),
        ("$EA_INFORMATION", 0xD0, IN_RECORD, 8, 8),
        ("$EA", 0xE0, 0, 0, 0x10000),
        ("$LOGGED_UTILITY_STREAM", 0x100, ANYWHERE, 0, 0x10000),
    ] {
        let mut one: Vec<u8> = units(name).collect();
        one.resize(128, 0);
        one.extend(words(&[kind, 0, 0, flags]));
        one.extend([least, most].into_iter().flat_map(u64::to_le_bytes));
        all.extend(one);
    }
    all.resize(DEFINITIONS_LEN as usize, 0);
    all
}

/// The first sector, which says what the volume is and where its records are. It has no program: nothing starts by it.
pub fn boot(sectors: u64, before: u64, records: u64, mirror: u64, serial: u64) -> Vec<u8> {
    let mut boot = vec![0; SECTOR as usize];
    let mut put = |at: usize, bytes: &[u8]| boot[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &[0xEB, 0x52, 0x90]);
    put(3, b"NTFS    ");
    put(0xB, &(SECTOR as u16).to_le_bytes());
    put(0xD, &[(CLUSTER / SECTOR) as u8]);
    // A disk that is not taken out, and the form of disks of long ago.
    put(0x15, &[0xF8]);
    put(0x18, &[63, 0, 255, 0]);
    put(0x1C, &(before as u32).to_le_bytes());
    put(0x24, &[0x80, 0, 0x80, 0]);
    for (at, word) in [
        (0x28, sectors),
        (0x30, records),
        (0x38, mirror),
        (0x48, serial),
    ] {
        put(at, &word.to_le_bytes());
    }
    // A record has 2 to the power of 10 bytes, and a block of a list has one cluster.
    put(0x40, &(-10i8).to_le_bytes());
    put(0x44, &[1]);
    put(0x1FE, &[0x55, 0xAA]);
    boot
}

/// How the rights are in their file: each behind the one before, and all of it a second time behind each part.
const PART: u64 = 256 << 10;
pub const RIGHT_HEAD: usize = 20;

/// Where each of the rights is in that file, and how long it is there. The end of the file is behind them.
pub fn places_of_rights(rights: &[Vec<u8>]) -> (Vec<(u64, u32)>, u64) {
    let (mut at, mut end, mut places) = (0u64, 0, Vec::new());
    for one in rights {
        let len = (RIGHT_HEAD + one.len()) as u64;
        if at % PART + len > PART {
            // The next part is behind the copy of this one.
            at = at.next_multiple_of(PART) + PART;
        }
        places.push((at, len as u32));
        end = at + len + PART;
        at = (at + len).next_multiple_of(16);
        if at % PART == 0 {
            at += PART;
        }
    }
    (places, end)
}

/// What NTFS finds the rights by.
pub fn sum_of_rights(rights: &[u8]) -> u32 {
    rights.chunks(4).fold(0u32, |sum, four| {
        let mut word = [0; 4];
        word[..four.len()].copy_from_slice(four);
        sum.rotate_left(3).wrapping_add(u32::from_le_bytes(word))
    })
}

/// What is before one of the rights in their file, and in the lists of them.
pub fn head_of_rights(rights: &[u8], id: u32, (at, len): (u64, u32)) -> Vec<u8> {
    let mut head = words(&[sum_of_rights(rights), id]);
    head.extend(at.to_le_bytes());
    head.extend(len.to_le_bytes());
    head
}

/// Puts what of the right `one` with the number `id` is in the file of the rights from `at` on into `into`.
pub fn read_right(one: &[u8], id: u32, place: (u64, u32), at: u64, into: &mut [u8]) {
    let end = at + into.len() as u64;
    for copy in [0, PART] {
        let from = place.0 + copy;
        let to = from + u64::from(place.1);
        if to <= at || from >= end {
            continue;
        }
        let bytes = [head_of_rights(one, id, place), one.to_vec()].concat();
        let (first, last) = (from.max(at), to.min(end));
        into[(first - at) as usize..(last - at) as usize]
            .copy_from_slice(&bytes[(first - from) as usize..(last - from) as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr8_the_rights_are_there_twice_and_none_is_across_two_parts() {
        let rights: Vec<Vec<u8>> = (0..300)
            .map(|index| vec![index as u8; 1000 + index * 7])
            .collect();
        let (places, end) = places_of_rights(&rights);
        assert!(end > 2 * PART);
        for (one, (at, len)) in rights.iter().zip(&places) {
            assert_eq!(at / PART % 2, 0);
            assert_eq!(at / PART, (at + u64::from(*len) - 1) / PART);
            assert_eq!(at % 16, 0);
            for copy in [0, PART] {
                let mut read = vec![0; one.len()];
                let from = at + copy + RIGHT_HEAD as u64;
                read_right(one, 7, (*at, *len), from, &mut read);
                assert!(read == *one);
            }
        }
        assert_eq!(sum_of_rights(&[1, 0, 0, 0x20, 2, 0, 0, 0]), 0xB);
        assert_eq!(definitions().len() as u64, DEFINITIONS_LEN);
        // What everybody who has such a sum compares it with.
        let about = about_letters(b"123456789");
        assert_eq!(about[8..16], 0xAE8B_1486_0A79_9888u64.to_le_bytes());
        assert_eq!(super::rights().len(), 0x68);
    }
}
