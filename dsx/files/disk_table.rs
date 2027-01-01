//! The partition table of a disk, in the bytes that a disk has it in.
//!
//! A host tells every program which partitions its disks have, and lets only an administrator read the disks.
//! So a guest that is shown a disk before anybody was asked gets a table that is written here, from what the
//! host told. It has what the host's own programs show of it: where each partition is, and its kind and name.
//! What a host does not tell, as the code that an old computer starts with, is zeros here.
//!
//! The bytes are whole pages ([`PAGE`]), since a guest reads no less of a disk. What else is in those pages is
//! zeros too.

use dsx_base::crc32::crc32;

/// What a guest reads at once at the least.
pub const PAGE: u64 = 4096;

/// A partition of a disk with a GPT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GptPart {
    /// Its number, from 1 on. Each place of the table is that of a number.
    pub number: u32,
    /// Where it begins, and how long it is, in bytes.
    pub start: u64,
    pub length: u64,
    /// Both as the disk has them: the first three of a GUID's numbers with their lowest byte first.
    pub kind: [u8; 16],
    pub id: [u8; 16],
    pub attributes: u64,
    pub name: [u16; 36],
}

/// A partition of an MBR, or the part of the disk that has the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MbrPart {
    pub start: u64,
    pub length: u64,
    pub kind: u8,
    pub is_active: bool,
}

impl MbrPart {
    /// Whether it has partitions of its own in it, and is none itself.
    fn is_extended(&self) -> bool {
        [0x05, 0x0f, 0x85].contains(&self.kind)
    }
}

/// How a disk is divided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    Gpt {
        id: [u8; 16],
        /// The part of the disk, in bytes, that partitions may be in, and how many there may be.
        usable: std::ops::Range<u64>,
        most: u32,
        parts: Vec<GptPart>,
    },
    Mbr {
        signature: u32,
        /// The table at the disk's beginning, and then that of each partition in the extended one, in the
        /// order in which each says where the next is.
        tables: Vec<[Option<MbrPart>; 4]>,
    },
    /// The host knows no table on it.
    None,
}

impl Layout {
    /// An MBR with its partitions `first`, whose extended one has `others` in it, in their order. Where the
    /// table of each of those is no host says, and each has it right after the partition before here.
    pub fn mbr(signature: u32, first: [Option<MbrPart>; 4], others: &[MbrPart]) -> Layout {
        let mut tables = vec![first];
        let extended = first.iter().flatten().find(|part| part.is_extended());
        let mut at = extended.map_or(0, |part| part.start);
        for (number, part) in others.iter().enumerate() {
            let end = part.start.saturating_add(part.length);
            let next = others.get(number + 1).map(|next| MbrPart {
                start: end,
                length: (next.start.saturating_add(next.length)).saturating_sub(end),
                kind: 0x05,
                is_active: false,
            });
            // There is no room for its table, so the list of them ends here.
            if at >= part.start {
                break;
            }
            tables.push([Some(*part), next, None, None]);
            at = end;
        }
        Layout::Mbr { signature, tables }
    }
}

/// A disk as the host tells everybody of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub size: u64,
    pub sector: u64,
    pub layout: Layout,
}

/// Parts of a disk, each whole pages from a multiple of a page on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table(Vec<(u64, Vec<u8>)>);

const GPT_ENTRY: usize = 128;
const GPT_HEAD: usize = 92;

fn put(into: &mut [u8], at: usize, bytes: &[u8]) {
    into[at..at + bytes.len()].copy_from_slice(bytes);
}

impl Table {
    /// The table of `about`. An error says what of it no table could have.
    pub fn of(about: &About) -> Result<Table, String> {
        let About {
            size,
            sector,
            layout,
        } = about;
        if !(512..=PAGE).contains(sector) || !sector.is_power_of_two() || *size < 2 * PAGE {
            return Err(format!("a disk of {size} bytes in sectors of {sector}"));
        }
        // What is after the last whole sector is no part of it.
        let disk = Disk {
            size: size - size % sector,
            sector: *sector,
        };
        match layout {
            Layout::Gpt {
                id,
                usable,
                most,
                parts,
            } => disk.gpt(id, usable, *most, parts),
            Layout::Mbr { signature, tables } => disk.mbr(*signature, tables),
            Layout::None => {
                let mut table = Table::default();
                table.put(0, &[0], disk.size);
                Ok(table)
            }
        }
    }

    /// Has `bytes` at `at`, in the pages that it is in of a disk of `size` bytes.
    fn put(&mut self, at: u64, bytes: &[u8], size: u64) {
        let (first, end) = (
            at - at % PAGE,
            (at + bytes.len() as u64).next_multiple_of(PAGE),
        );
        for page in (first..end).step_by(PAGE as usize) {
            let place = match self.0.binary_search_by_key(&page, |(at, _)| *at) {
                Ok(place) => place,
                Err(place) => {
                    let length = PAGE.min(size - page);
                    self.0.insert(place, (page, vec![0; length as usize]));
                    place
                }
            };
            let (from, to) = (at.max(page), (at + bytes.len() as u64).min(page + PAGE));
            let part = &bytes[(from - at) as usize..(to - at) as usize];
            put(&mut self.0[place].1, (from - page) as usize, part);
        }
    }

    /// Fills `into` with what is at `at` when all of that is in the table. Whether it was.
    pub fn read(&self, at: u64, into: &mut [u8]) -> bool {
        let mut done = 0;
        while done < into.len() {
            let now = at + done as u64;
            let Ok(place) = (self.0).binary_search_by_key(&(now - now % PAGE), |(at, _)| *at)
            else {
                return false;
            };
            let page = self.0[place].1.get((now % PAGE) as usize..);
            let Some(page) = page.filter(|page| !page.is_empty()) else {
                return false;
            };
            let some = page.len().min(into.len() - done);
            into[done..done + some].copy_from_slice(&page[..some]);
            done += some;
        }
        true
    }

    /// Whether the table has these bytes.
    pub fn has(&self, at: u64, length: u64) -> bool {
        let Some(end) = at.checked_add(length) else {
            return false;
        };
        let mut now = at;
        while now < end {
            let page = now - now % PAGE;
            match (self.0).binary_search_by_key(&page, |(at, _)| *at) {
                Ok(place) if page + self.0[place].1.len() as u64 > now => {
                    now = page + self.0[place].1.len() as u64;
                }
                _ => return false,
            }
        }
        true
    }

    /// It for another process, which has it with [`Table::parse`].
    pub fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (at, page) in &self.0 {
            bytes.extend(at.to_le_bytes());
            bytes.extend((page.len() as u32).to_le_bytes());
            bytes.extend(page);
        }
        bytes
    }

    pub fn parse(mut bytes: &[u8]) -> Option<Table> {
        let mut table = Table::default();
        while !bytes.is_empty() {
            let (at, rest) = bytes.split_first_chunk()?;
            let (length, rest) = rest.split_first_chunk()?;
            let length = u32::from_le_bytes(*length) as usize;
            let (page, rest) = rest.split_at_checked(length)?;
            let at = u64::from_le_bytes(*at);
            let follows = table.0.last().is_none_or(|(before, _)| *before < at);
            if !follows || at % PAGE != 0 || !(1..=PAGE as usize).contains(&length) {
                return None;
            }
            table.0.push((at, page.to_vec()));
            bytes = rest;
        }
        Some(table)
    }
}

struct Disk {
    size: u64,
    sector: u64,
}

impl Disk {
    fn gpt(
        &self,
        id: &[u8; 16],
        usable: &std::ops::Range<u64>,
        most: u32,
        parts: &[GptPart],
    ) -> Result<Table, String> {
        let sector = self.sector;
        let last = self.size / sector - 1;
        // More than any host makes, and than fits before the first partition of any.
        let most = most.clamp(128, 1024).next_multiple_of(4);
        let mut entries = vec![0; most as usize * GPT_ENTRY];
        for part in parts {
            let place = (part.number as usize).checked_sub(1);
            let entry =
                place.and_then(|place| entries.get_mut(place * GPT_ENTRY..)?.get_mut(..GPT_ENTRY));
            let end = part.start.checked_add(part.length);
            let is_one = part.length != 0 && end.is_some_and(|end| end <= self.size);
            let (Some(entry), true) = (entry, is_one) else {
                return Err(format!("its partition {} is not on it", part.number));
            };
            if entry.iter().any(|byte| *byte != 0) {
                return Err(format!("it has two partitions {}", part.number));
            }
            put(entry, 0, &part.kind);
            put(entry, 16, &part.id);
            put(entry, 32, &(part.start / sector).to_le_bytes());
            put(
                entry,
                40,
                &((part.start + part.length) / sector - 1).to_le_bytes(),
            );
            put(entry, 48, &part.attributes.to_le_bytes());
            for (at, unit) in part.name.iter().enumerate() {
                put(entry, 56 + at * 2, &unit.to_le_bytes());
            }
        }
        let room = (entries.len() as u64).div_ceil(sector);
        if last < 2 * room + 4 {
            return Err(format!("a table of {most} partitions does not fit on it"));
        }
        let (first_usable, last_usable) = match usable.is_empty() {
            true => (2 + room, last - room - 1),
            false => (usable.start / sector, usable.end / sector - 1),
        };
        let head = |own: u64, other: u64, at: u64| {
            let mut head = vec![0; GPT_HEAD];
            put(&mut head, 0, b"EFI PART");
            put(&mut head, 8, &0x0001_0000u32.to_le_bytes());
            put(&mut head, 12, &(GPT_HEAD as u32).to_le_bytes());
            put(&mut head, 24, &own.to_le_bytes());
            put(&mut head, 32, &other.to_le_bytes());
            put(&mut head, 40, &first_usable.to_le_bytes());
            put(&mut head, 48, &last_usable.to_le_bytes());
            put(&mut head, 56, id);
            put(&mut head, 72, &at.to_le_bytes());
            put(&mut head, 80, &most.to_le_bytes());
            put(&mut head, 84, &(GPT_ENTRY as u32).to_le_bytes());
            put(&mut head, 88, &crc32(&entries).to_le_bytes());
            let sum = crc32(&head);
            put(&mut head, 16, &sum.to_le_bytes());
            head
        };
        // For a program that knows no GPT the whole disk is taken.
        let whole = MbrPart {
            start: sector,
            length: last.min(u32::MAX.into()) * sector,
            kind: 0xee,
            is_active: false,
        };
        let mut table = Table::default();
        let first = self.table(0, 0, &[Some(whole), None, None, None])?;
        table.put(0, &first, self.size);
        table.put(sector, &head(1, last, 2), self.size);
        table.put(2 * sector, &entries, self.size);
        table.put((last - room) * sector, &entries, self.size);
        table.put(last * sector, &head(last, 1, last - room), self.size);
        Ok(table)
    }

    fn mbr(&self, signature: u32, tables: &[[Option<MbrPart>; 4]]) -> Result<Table, String> {
        let mut table = Table::default();
        // Where the table that is written now is, and where the extended partition begins.
        let (mut at, mut extended) = (0, 0);
        for (number, parts) in tables.iter().enumerate() {
            let mut bytes = self.table(at, extended, parts)?;
            if number == 0 {
                put(&mut bytes, 440, &signature.to_le_bytes());
            }
            table.put(at, &bytes, self.size);
            let next = parts.iter().flatten().find(|part| part.is_extended());
            let Some(next) = next else {
                break;
            };
            if next.start <= at {
                return Err("its partitions have no end".to_owned());
            }
            at = next.start;
            if extended == 0 {
                extended = at;
            }
        }
        if tables.is_empty() {
            return Err("its table is none".to_owned());
        }
        Ok(table)
    }

    /// The sector at `at` with the places of four partitions.
    fn table(
        &self,
        at: u64,
        extended: u64,
        parts: &[Option<MbrPart>; 4],
    ) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; 512];
        for (number, part) in parts.iter().enumerate() {
            let Some(part) = part else {
                continue;
            };
            // A partition counts from its own table, and the next table from the first of them.
            let from = if part.is_extended() { extended } else { at };
            let end = part.start.checked_add(part.length);
            let start = part
                .start
                .checked_sub(from)
                .map(|start| start / self.sector);
            let start = start.and_then(|start| u32::try_from(start).ok());
            let length = u32::try_from(part.length / self.sector).ok();
            let ((Some(start), Some(length)), true) =
                ((start, length), end.is_some_and(|end| end <= self.size))
            else {
                return Err(format!("its partition {} is not on it", number + 1));
            };
            let entry = &mut bytes[446 + number * 16..][..16];
            entry[0] = if part.is_active { 0x80 } else { 0 };
            entry[4] = part.kind;
            // The old form of a place, which says here that it is too far away for it.
            put(entry, 1, &[0xfe, 0xff, 0xff]);
            put(entry, 5, &[0xfe, 0xff, 0xff]);
            put(entry, 8, &start.to_le_bytes());
            put(entry, 12, &length.to_le_bytes());
        }
        put(&mut bytes, 510, &[0x55, 0xaa]);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn sectors(table: &Table, at: u64, count: usize, sector: u64) -> Vec<u8> {
        let mut bytes = vec![0xa5; count * sector as usize];
        assert!(table.read(at * sector, &mut bytes), "nothing at {at}");
        bytes
    }

    fn number(bytes: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
    }

    fn small(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    fn part(number: u32, start: u64, length: u64) -> GptPart {
        let mut name = [0; 36];
        name[0] = b'A'.into();
        GptPart {
            number,
            start,
            length,
            kind: [number as u8; 16],
            id: [7; 16],
            attributes: 1,
            name,
        }
    }

    /// A disk that is no multiple of a page long, as many are.
    fn gpt(sector: u64) -> About {
        let size = 64 * MIB + sector;
        About {
            size,
            sector,
            layout: Layout::Gpt {
                id: [9; 16],
                usable: 34 * 512..size - 33 * 512,
                most: 128,
                parts: vec![part(1, 34 * sector, MIB), part(4, 8 * MIB, 16 * MIB)],
            },
        }
    }

    /// What a program reads of it is a whole table with its copy, and both have the right sums.
    #[test]
    fn l_fr16_a_gpt_is_written_with_its_copy_and_their_sums() {
        for sector in [512, 4096] {
            let about = gpt(sector);
            let table = Table::of(&about).unwrap();
            let last = about.size / sector - 1;
            let first = sectors(&table, 0, 1, sector);
            assert_eq!((first[450], &first[510..512]), (0xee, &[0x55, 0xaa][..]));
            for (own, other) in [(1, last), (last, 1)] {
                let mut head = sectors(&table, own, 1, sector)[..GPT_HEAD].to_vec();
                assert_eq!(&head[..8], b"EFI PART");
                assert_eq!((number(&head, 24), number(&head, 32)), (own, other));
                let (sum, of_entries) = (small(&head, 16), small(&head, 88));
                put(&mut head, 16, &[0; 4]);
                assert_eq!(crc32(&head), sum);
                let count = (128 * GPT_ENTRY as u64).div_ceil(sector) as usize;
                let entries = sectors(&table, number(&head, 72), count, sector);
                assert_eq!(crc32(&entries), of_entries);
                assert_eq!(number(&entries, 32), 34);
                let fourth = &entries[3 * GPT_ENTRY..];
                assert_eq!(fourth[0], 4);
                assert_eq!(number(fourth, 32), 8 * MIB / sector);
                assert_eq!(number(fourth, 40), 24 * MIB / sector - 1);
                assert!(entries[GPT_ENTRY..3 * GPT_ENTRY].iter().all(|it| *it == 0));
            }
            // What is in the partitions is not known, and nobody is told that it is zeros.
            assert!(!table.has(8 * MIB, 512));
            assert!(!table.read(32 * MIB, &mut [0; 512]));
            assert!(!table.has(0, about.size));
            assert!(!table.has(about.size, 512));
        }
    }

    #[test]
    fn l_fr16_an_mbr_says_where_the_partitions_in_the_extended_one_are() {
        let one = |start: u64, length: u64, kind| {
            Some(MbrPart {
                start: start * MIB,
                length: length * MIB,
                kind,
                is_active: start == 1,
            })
        };
        let about = About {
            size: 64 * MIB,
            sector: 512,
            layout: Layout::Mbr {
                signature: 0x1234_5678,
                tables: vec![
                    [one(1, 7, 7), one(8, 50, 0x0f), None, None],
                    [one(9, 10, 0x83), one(20, 11, 5), None, None],
                    [one(21, 10, 0x83), None, None, None],
                ],
            },
        };
        let table = Table::of(&about).unwrap();
        let places = |at: u64| {
            let bytes = sectors(&table, at * MIB / 512, 1, 512);
            assert_eq!(&bytes[510..], [0x55, 0xaa]);
            [446, 462].map(|at| (bytes[at + 4], u64::from(small(&bytes, at + 8)) * 512 / MIB))
        };
        assert_eq!(places(0), [(7, 1), (0x0f, 8)]);
        // The third table is 12 MiB after the beginning of the extended partition.
        assert_eq!(places(8), [(0x83, 1), (5, 12)]);
        assert_eq!(places(20), [(0x83, 1), (0, 0)]);
        let first = sectors(&table, 0, 1, 512);
        assert_eq!((small(&first, 440), first[446]), (0x1234_5678, 0x80));
        assert!(!table.has(9 * MIB, 512));
    }

    #[test]
    fn l_fr16_a_host_that_does_not_say_where_the_inner_tables_are_gets_ones_that_lead_on() {
        let part = |start: u64, length: u64, kind| MbrPart {
            start: start * MIB,
            length: length * MIB,
            kind,
            is_active: false,
        };
        let first = [Some(part(1, 7, 7)), Some(part(8, 50, 5)), None, None];
        let others = [part(9, 10, 0x83), part(20, 10, 0x82), part(31, 5, 7)];
        let about = About {
            size: 64 * MIB,
            sector: 512,
            layout: Layout::mbr(1, first, &others),
        };
        let table = Table::of(&about).unwrap();
        // As a program goes through them: the next one counts from the first.
        let (mut at, mut found) = (8 * MIB, Vec::new());
        loop {
            let bytes = sectors(&table, at / 512, 1, 512);
            let place = |from: usize| u64::from(small(&bytes, from + 8)) * 512;
            found.push((bytes[450], (at + place(446)) / MIB));
            if bytes[466] == 0 {
                break;
            }
            at = 8 * MIB + place(462);
        }
        assert_eq!(found, [(0x83, 9), (0x82, 20), (7, 31)]);
    }

    #[test]
    fn l_fr16_a_table_that_cannot_be_is_an_error() {
        let with = |change: &dyn Fn(&mut Vec<GptPart>)| {
            let mut about = gpt(512);
            if let Layout::Gpt { parts, .. } = &mut about.layout {
                change(parts);
            }
            Table::of(&about)
        };
        assert!(with(&|_| {}).is_ok());
        assert!(with(&|parts| parts[0].number = 0).is_err());
        assert!(with(&|parts| parts[0].number = 4).is_err());
        assert!(with(&|parts| parts[0].number = 129).is_err());
        assert!(with(&|parts| parts[0].length = u64::MAX).is_err());
        let round = MbrPart {
            start: 0,
            length: MIB,
            kind: 5,
            is_active: false,
        };
        let about = About {
            size: 64 * MIB,
            sector: 512,
            layout: Layout::Mbr {
                signature: 0,
                tables: vec![[Some(round), None, None, None]; 2],
            },
        };
        assert!(Table::of(&about).is_err());
    }

    #[test]
    fn l_fr16_a_table_is_the_same_in_the_other_process() {
        let table = Table::of(&gpt(512)).unwrap();
        let bytes = table.bytes();
        assert_eq!(Table::parse(&bytes), Some(table));
        assert_eq!(Table::parse(&bytes[..bytes.len() - 1]), None);
        assert_eq!(Table::parse(&[bytes.clone(), bytes].concat()), None);
        // A disk without a table has nothing in its first page, as far as anybody was told.
        let none = About {
            size: 64 * MIB,
            sector: 512,
            layout: Layout::None,
        };
        let none = Table::of(&none).unwrap();
        assert!(none.has(0, PAGE) && !none.has(PAGE, 512));
    }
}
