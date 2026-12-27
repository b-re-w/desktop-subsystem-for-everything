//! What a guest wrote to its disk, beside the bytes that the disk is made of.
//!
//! There are two files. One is as long as the disk and has holes wherever nothing was written, so it takes the room of
//! what was written and no more. The other says for each cluster whether it is to be read from there.
//!
//! A disk may lose what was written to it since it was last told to keep all, and it may keep any part of that. It never
//! has anything else in the place of a cluster than what was there or what was written. So a cluster is said to be
//! written only when its bytes are on the host's disk:
//!
//! 1. The bytes go into the first file, and a mark for now into the second.
//! 2. When the guest says that all is to be kept, the first file is brought to the host's disk, then the marks for good,
//!    then the second file.
//!
//! The marks for now count when this process ends without a word and the host goes on: what it wrote is with the host
//! then. Once the host was started anew they say nothing, since any of the two files may have been brought to the disk
//! without the other.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};

use dsx_files::bytes::Bytes;
use dsx_files::folder::Sparse;

use crate::CLUSTER;

const MARK: &[u8; 8] = b"dswmark1";
/// How long the head of the second file is, and one page of marks, which is for so many clusters.
const PAGE: u64 = 4096;
const A_PAGE: u64 = PAGE * 8;

/// What tells one start of the host from every other one.
pub type Start = [u8; 16];

pub struct Written<B> {
    base: B,
    len: u64,
    data: Sparse,
    marks: Mutex<Marks>,
}

struct Marks {
    file: Sparse,
    /// How long all marks are, in whole pages. Those for good are behind the head, and those for now behind them.
    len: u64,
    /// What the places of the disk belong to, 0 as long as nothing was written.
    of: u64,
    /// The pages of marks that were asked for.
    pages: HashMap<u64, Box<[u8; PAGE as usize]>>,
    /// Those with marks for now alone.
    new: BTreeSet<u64>,
}

fn wrong(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn marks_len(len: u64) -> u64 {
    len.div_ceil(CLUSTER).div_ceil(A_PAGE) * PAGE
}

/// What the second file says that the places of its disk belong to. `None` for one that says nothing.
pub fn belongs_to(marks: &File) -> io::Result<Option<u64>> {
    let len = marks.metadata()?.len();
    if len < PAGE {
        return Ok(None);
    }
    let mut head = [0; 48];
    io::Read::read_exact(&mut &*marks, &mut head)?;
    let of = u64::from_le_bytes(std::array::from_fn(|at| head[40 + at]));
    Ok((head.starts_with(MARK) && of != 0).then_some(of))
}

impl Marks {
    fn open(file: File, disk: u64, now: Start) -> io::Result<Marks> {
        let is_new = file.metadata()?.len() == 0;
        let len = marks_len(disk);
        if !is_new && file.metadata()?.len() != PAGE + 2 * len {
            return Err(wrong("what was written is not of this disk"));
        }
        let mut marks = Marks {
            file: Sparse::of(file, PAGE + 2 * len)?,
            len,
            of: 0,
            pages: HashMap::new(),
            new: BTreeSet::new(),
        };
        let mut head = [0; 48];
        marks.file.read(0, &mut head)?;
        if !is_new && head != [0; 48] {
            let word =
                |at: usize| u64::from_le_bytes(std::array::from_fn(|index| head[at + index]));
            if !head.starts_with(MARK) || word(8) != disk {
                return Err(wrong("what was written is not of this disk"));
            }
            marks.of = word(40);
            if head[16..32] != now {
                // The host was started anew since.
                marks.file.clear(PAGE + len, len)?;
                marks.file.sync()?;
            }
        }
        marks.write_head(disk, now)?;
        Ok(marks)
    }

    fn write_head(&self, disk: u64, now: Start) -> io::Result<()> {
        let mut head = MARK.to_vec();
        head.extend(disk.to_le_bytes());
        head.extend(now);
        head.extend([0; 8]);
        head.extend(self.of.to_le_bytes());
        self.file.write(0, &head)?;
        self.file.sync()
    }

    fn page(&mut self, number: u64) -> io::Result<&mut [u8; PAGE as usize]> {
        if !self.pages.contains_key(&number) {
            let mut page = Box::new([0; PAGE as usize]);
            self.file.read(PAGE + number * PAGE, &mut page[..])?;
            let mut now = [0; PAGE as usize];
            self.file.read(PAGE + self.len + number * PAGE, &mut now)?;
            if now
                .iter()
                .zip(page.iter())
                .any(|(now, sure)| now & !sure != 0)
            {
                self.new.insert(number);
            }
            page.iter_mut()
                .zip(now)
                .for_each(|(page, now)| *page |= now);
            self.pages.insert(number, page);
        }
        self.pages
            .get_mut(&number)
            .map(|page| &mut **page)
            .ok_or_else(|| wrong("a page of marks is gone"))
    }

    fn has(&mut self, cluster: u64) -> io::Result<bool> {
        let at = cluster % A_PAGE;
        Ok(self.page(cluster / A_PAGE)?[at as usize / 8] >> (at % 8) & 1 != 0)
    }

    /// Whether the clusters from `first` on are written, and how many of the next `most` are the same in that.
    fn alike(&mut self, first: u64, most: u64) -> io::Result<(bool, u64)> {
        let is = self.has(first)?;
        let mut count = 1;
        while count < most && self.has(first + count)? == is {
            count += 1;
        }
        Ok((is, count))
    }

    /// Marks `count` clusters from `first` on for now.
    fn set(&mut self, first: u64, count: u64) -> io::Result<()> {
        let mut next = first;
        while next < first + count {
            let number = next / A_PAGE;
            let end = (first + count).min((number + 1) * A_PAGE);
            let page = self.page(number)?;
            let (from, to) = (
                (next % A_PAGE) as usize / 8,
                ((end - 1) % A_PAGE) as usize / 8,
            );
            let had = page[from..=to].to_vec();
            for cluster in next..end {
                let at = (cluster % A_PAGE) as usize;
                page[at / 8] |= 1 << (at % 8);
            }
            let now = page[from..=to].to_vec();
            if now != had {
                self.file
                    .write(PAGE + self.len + number * PAGE + from as u64, &now)?;
                self.new.insert(number);
            }
            next = end;
        }
        Ok(())
    }

    /// Has all marks for now be marks for good. What they say is on the disk already.
    fn keep(&mut self) -> io::Result<()> {
        if self.new.is_empty() {
            return Ok(());
        }
        for number in &self.new {
            if let Some(page) = self.pages.get(number) {
                self.file.write(PAGE + number * PAGE, &page[..])?;
            }
        }
        self.file.sync()?;
        self.new.clear();
        Ok(())
    }
}

impl<B: Bytes> Written<B> {
    /// What was written to the disk `base`, which has `len` bytes, as it is in the files `data` and `marks`. Both may be
    /// empty. This is the only one who uses them. `now` tells this start of the host.
    pub fn open(base: B, len: u64, data: File, marks: File, now: Start) -> io::Result<Self> {
        Ok(Self {
            base,
            len,
            data: Sparse::of(data, len.next_multiple_of(CLUSTER))?,
            marks: Mutex::new(Marks::open(marks, len, now)?),
        })
    }

    pub fn base(&self) -> &B {
        &self.base
    }

    fn marks(&self) -> MutexGuard<'_, Marks> {
        self.marks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn within(&self, at: u64, len: u64) -> io::Result<()> {
        match at.checked_add(len) {
            Some(end) if end <= self.len => Ok(()),
            _ => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }

    /// Writes `bytes` at `at`. `of` is what the places of the disk belong to, and is kept with the first write.
    pub fn write(&self, at: u64, bytes: &[u8], of: u64) -> io::Result<()> {
        self.within(at, bytes.len() as u64)?;
        if bytes.is_empty() {
            return Ok(());
        }
        let mut marks = self.marks();
        self.belong(&mut marks, of)?;
        let end = at + bytes.len() as u64;
        let (first, last) = (at / CLUSTER, (end - 1) / CLUSTER);
        // A cluster is written as a whole. What of the first and the last one is not is what is there.
        for (cluster, is_whole) in [
            (first, at % CLUSTER == 0 && end >= (first + 1) * CLUSTER),
            (last, end % CLUSTER == 0 && at <= last * CLUSTER),
        ] {
            if !is_whole && !marks.has(cluster)? {
                let from = cluster * CLUSTER;
                let mut there = vec![0; (self.len - from).min(CLUSTER) as usize];
                self.base.read(from, &mut there)?;
                self.data.write(from, &there)?;
                marks.set(cluster, 1)?;
            }
        }
        self.data.write(at, bytes)?;
        marks.set(first, last - first + 1)
    }

    fn belong(&self, marks: &mut Marks, of: u64) -> io::Result<()> {
        match marks.of {
            0 => {
                marks.of = of;
                marks.file.write(40, &of.to_le_bytes())?;
                marks.file.sync()
            }
            known if known == of => Ok(()),
            _ => Err(wrong("what was written is of another state of the disk")),
        }
    }

    /// Has all that was written until now be there after whatever happens to the host.
    pub fn keep(&self) -> io::Result<()> {
        let mut marks = self.marks();
        self.data.sync()?;
        marks.keep()
    }

    /// Nobody needs these bytes any more. They read as zeros, and the host has the room of whole clusters back.
    pub fn forget(&self, at: u64, len: u64, of: u64) -> io::Result<()> {
        self.within(at, len)?;
        let (first, end) = (at.div_ceil(CLUSTER), (at + len) / CLUSTER);
        if first >= end {
            // It has no whole cluster.
            return self.write(at, &vec![0; len as usize], of);
        }
        let (before, behind) = (first * CLUSTER - at, at + len - end * CLUSTER);
        self.write(at, &vec![0; before as usize], of)?;
        self.write(end * CLUSTER, &vec![0; behind as usize], of)?;
        let mut marks = self.marks();
        self.belong(&mut marks, of)?;
        // Emptied before it is marked: there may be bytes there whose marks were lost with the host.
        self.data.clear(first * CLUSTER, (end - first) * CLUSTER)?;
        marks.set(first, end - first)
    }
}

impl<B: Bytes> Bytes for Written<B> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        self.within(at, into.len() as u64)?;
        let (mut at, mut rest) = (at, into);
        while !rest.is_empty() {
            let cluster = at / CLUSTER;
            let most = (at + rest.len() as u64).div_ceil(CLUSTER) - cluster;
            let (is_written, count) = self.marks().alike(cluster, most)?;
            let len = ((cluster + count) * CLUSTER - at).min(rest.len() as u64) as usize;
            let (now, later) = rest.split_at_mut(len);
            match is_written {
                true => self.data.read(at, now)?,
                false => self.base.read(at, now)?,
            }
            (at, rest) = (at + len as u64, later);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::path::PathBuf;

    const LEN: usize = 200 << 20;

    struct Numbered;

    fn numbered(at: u64) -> u8 {
        (at / 512 * 7 + 1) as u8
    }

    impl Bytes for Numbered {
        fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
            let all = into.iter_mut().zip(at..);
            all.for_each(|(into, at)| *into = numbered(at));
            Ok(())
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let name = format!("dsw-written-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            Folder(folder)
        }

        fn open(&self, start: u8) -> Written<Numbered> {
            let open = |name: &str| {
                let mut how = OpenOptions::new();
                let how = how.read(true).write(true).create(true).truncate(false);
                how.open(self.0.join(name)).unwrap()
            };
            Written::open(
                Numbered,
                LEN as u64,
                open("data"),
                open("marks"),
                [start; 16],
            )
            .unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn w_fr8_what_was_written_is_read_and_everything_else_is_as_it_was() {
        let folder = Folder::new("read");
        let disk = folder.open(1);
        let mut expected: Vec<u8> = (0..LEN as u64).map(numbered).collect();
        let mut write = |at: usize, len: usize, byte: u8| {
            disk.write(at as u64, &vec![byte; len], 3).unwrap();
            expected[at..at + len].fill(byte);
        };
        // In a cluster, over two, whole ones, over the edge of a page of marks, and at the end.
        for (index, (at, len)) in [
            (512, 512),
            (1024, 1024),
            (4096 * 3 + 3584, 1024),
            (4096 * 10, 4096 * 20),
            ((128 << 20) - 4096 * 3 - 512, 4096 * 7),
            (LEN - 512, 512),
            (4096 * 12, 512),
        ]
        .into_iter()
        .enumerate()
        {
            write(at, len, 100 + index as u8);
        }
        assert!(disk.take(0, LEN).unwrap() == expected);
        // What nobody needs is zeros, written or not, and the rest is as it was.
        disk.forget(4096 * 15 + 512, 4096 * 30, 3).unwrap();
        expected[4096 * 15 + 512..][..4096 * 30].fill(0);
        assert!(disk.take(0, LEN).unwrap() == expected);
        assert!(disk.write(LEN as u64 - 256, &[0; 512], 3).is_err());
        assert!(disk.write(0, &[0; 512], 4).is_err());
        disk.keep().unwrap();
        drop(disk);
        assert!(folder.open(2).take(0, LEN).unwrap() == expected);
        let marks = File::open(folder.0.join("marks")).unwrap();
        assert_eq!(belongs_to(&marks).unwrap(), Some(3));
    }

    #[test]
    fn w_fr8_a_host_that_was_started_anew_has_what_was_kept_and_nothing_half() {
        let folder = Folder::new("kept");
        let disk = folder.open(1);
        disk.write(0, &[5; 4096], 1).unwrap();
        disk.keep().unwrap();
        disk.write(8192, &[6; 4096], 1).unwrap();
        drop(disk);
        let first = |disk: &Written<Numbered>, at: u64| disk.take(at, 1).unwrap()[0];
        // The process ended without a word, and the host has all that it wrote.
        let disk = folder.open(1);
        assert_eq!((first(&disk, 0), first(&disk, 8192)), (5, 6));
        drop(disk);
        // The host did: only what was to be kept is sure.
        let disk = folder.open(2);
        assert_eq!((first(&disk, 0), first(&disk, 8192)), (5, numbered(8192)));
        disk.write(8192, &[7; 512], 1).unwrap();
        // What was lost does not come back with a part of its cluster, nor with one that nobody needs.
        let all = disk.take(8192, 4096).unwrap();
        assert_eq!((all[0], all[512]), (7, numbered(8192 + 512)));
        disk.write(12288, &[8; 4096], 1).unwrap();
        let disk = {
            drop(disk);
            folder.open(4)
        };
        disk.forget(12288, 4096, 1).unwrap();
        assert_eq!(first(&disk, 12288), 0);
        disk.write(8192, &[7; 512], 1).unwrap();
        disk.keep().unwrap();
        drop(disk);
        assert_eq!(first(&folder.open(3), 8192), 7);
    }
}
