//! A disk with a volume as its one partition, as today's computers have them (GPT).

use std::io;
use std::ops::Range;

use dsx_base::crc32::crc32;
use dsx_files::bytes::Bytes;

use crate::SECTOR;

/// Where the partition begins, in sectors: a disk's first megabyte is left to its own things.
pub const BEFORE: u64 = 2048;
/// How many sectors are behind it: the list of partitions a second time, and the head for that.
const BEHIND: u64 = 33;
const ENTRIES: u64 = 128;
const ENTRY: usize = 128;

/// The kind of a partition with a volume of Windows, `EBD0A0A2-B9E5-4433-87C0-68B6B72699C7`.
const WITH_FILES: [u8; 16] = [
    0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7,
];

/// A disk, whose volume begins [`BEFORE`] sectors behind its beginning.
pub struct Disk<V> {
    volume: V,
    sectors: u64,
    /// What this disk is known by, and its partition.
    pub id: [u8; 16],
    pub partition: [u8; 16],
}

/// How many sectors a volume has on a disk of `len` bytes. `None` for one that is too small.
pub fn sectors_of_volume(len: u64) -> Option<u64> {
    (len / SECTOR)
        .checked_sub(BEFORE + BEHIND)
        .filter(|one| *one > 0)
}

impl<V: Bytes> Disk<V> {
    /// The disk whose volume is `volume`, of `sectors` sectors.
    pub fn new(volume: V, sectors: u64, id: [u8; 16], partition: [u8; 16]) -> Self {
        Self {
            volume,
            sectors,
            id,
            partition,
        }
    }

    pub fn len(&self) -> u64 {
        (BEFORE + self.sectors + BEHIND) * SECTOR
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn volume(&self) -> &V {
        &self.volume
    }

    fn entries(&self) -> Vec<u8> {
        let mut entries = Vec::with_capacity(ENTRY * ENTRIES as usize);
        entries.extend(WITH_FILES);
        entries.extend(self.partition);
        for sector in [BEFORE, BEFORE + self.sectors - 1] {
            entries.extend(sector.to_le_bytes());
        }
        entries.resize(ENTRY * ENTRIES as usize, 0);
        entries
    }

    /// The head that is in the sector `own`, whose list begins in `list`. The other one is in `other`.
    fn head(&self, own: u64, other: u64, list: u64) -> Vec<u8> {
        const LEN: usize = 92;
        let mut head = Vec::with_capacity(SECTOR as usize);
        head.extend(b"EFI PART");
        for word in [0x1_0000, LEN as u32, 0, 0] {
            head.extend(word.to_le_bytes());
        }
        let last = BEFORE + self.sectors - 1;
        for word in [own, other, 34, last.max(34)] {
            head.extend(word.to_le_bytes());
        }
        head.extend(self.id);
        head.extend(list.to_le_bytes());
        for word in [ENTRIES as u32, ENTRY as u32, crc32(&self.entries())] {
            head.extend(word.to_le_bytes());
        }
        let sum = crc32(&head);
        head[16..20].copy_from_slice(&sum.to_le_bytes());
        head.resize(SECTOR as usize, 0);
        head
    }

    /// What is before the volume: a partition of the old kind over the whole disk, which says that there is a newer list,
    /// then the head of that and the list.
    fn front(&self) -> Vec<u8> {
        let last = self.len() / SECTOR - 1;
        let mut front = vec![0; SECTOR as usize];
        front[446..462]
            .copy_from_slice(&[0, 0, 2, 0, 0xEE, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 0, 0, 0, 0]);
        let count = u32::try_from(last).unwrap_or(u32::MAX);
        front[458..462].copy_from_slice(&count.to_le_bytes());
        front[510..].copy_from_slice(&[0x55, 0xAA]);
        front.extend(self.head(1, last, 2));
        front.extend(self.entries());
        front.resize((BEFORE * SECTOR) as usize, 0);
        front
    }

    fn back(&self) -> Vec<u8> {
        let last = self.len() / SECTOR - 1;
        [self.entries(), self.head(last, 1, last - 32)].concat()
    }
}

/// The part of `into`, which begins at `at`, that is in `there`, and where that begins.
fn within<'a>(at: u64, into: &'a mut [u8], there: &Range<u64>) -> Option<(u64, &'a mut [u8])> {
    let from = there.start.max(at);
    let to = there.end.min(at + into.len() as u64);
    (from < to).then(|| {
        (
            from - there.start,
            &mut into[(from - at) as usize..(to - at) as usize],
        )
    })
}

impl<V: Bytes> Bytes for Disk<V> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let end = at.checked_add(into.len() as u64);
        if end.is_none_or(|end| end > self.len()) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let first = BEFORE * SECTOR;
        let last = first + self.sectors * SECTOR;
        if let Some((from, into)) = within(at, into, &(0..first)) {
            into.copy_from_slice(&self.front()[from as usize..][..into.len()]);
        }
        if let Some((from, into)) = within(at, into, &(first..last)) {
            self.volume.read(from, into)?;
        }
        if let Some((from, into)) = within(at, into, &(last..self.len())) {
            into.copy_from_slice(&self.back()[from as usize..][..into.len()]);
        }
        Ok(())
    }
}

/// What is behind the bytes of a disk of `len` bytes in a file that Windows takes for one (a fixed VHD).
pub fn end_of_vhd(len: u64, id: [u8; 16]) -> Vec<u8> {
    let mut end = Vec::with_capacity(SECTOR as usize);
    end.extend(b"conectix");
    end.extend(2u32.to_be_bytes());
    end.extend(0x1_0000u32.to_be_bytes());
    end.extend(u64::MAX.to_be_bytes());
    end.extend([0; 4]);
    end.extend(b"dsx ");
    end.extend(0x1_0000u32.to_be_bytes());
    end.extend(b"Wi2k");
    end.extend([len, len].into_iter().flat_map(u64::to_be_bytes));
    end.extend(form_of_old(len / SECTOR));
    end.extend(2u32.to_be_bytes());
    end.extend([0; 4]);
    end.extend(id);
    let sum = !end.iter().map(|byte| u32::from(*byte)).sum::<u32>();
    end[64..68].copy_from_slice(&sum.to_be_bytes());
    end.resize(SECTOR as usize, 0);
    end
}

/// The cylinders, heads and sectors that a disk of so many sectors would once have had, by the rule of the format.
fn form_of_old(sectors: u64) -> [u8; 4] {
    let sectors = sectors.min(65535 * 16 * 255);
    let (mut a_track, mut heads, mut tracks);
    if sectors >= 65535 * 16 * 63 {
        (a_track, heads) = (255, 16);
        tracks = sectors / a_track;
    } else {
        a_track = 17;
        tracks = sectors / a_track;
        heads = tracks.div_ceil(1024).max(4);
        if tracks >= heads * 1024 || heads > 16 {
            (a_track, heads) = (31, 16);
            tracks = sectors / a_track;
        }
        if tracks >= heads * 1024 {
            (a_track, heads) = (63, 16);
            tracks = sectors / a_track;
        }
    }
    let cylinders = ((tracks / heads) as u16).to_be_bytes();
    [cylinders[0], cylinders[1], heads as u8, a_track as u8]
}
