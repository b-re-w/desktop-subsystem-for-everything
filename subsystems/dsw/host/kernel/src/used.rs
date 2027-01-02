//! What a guest does with its disk: which files it reads, how much of each, and how long it stands still for that. The
//! places are noted as they come, and get their names only when somebody is told.

use std::collections::HashMap;
use std::io::Result;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use dsw_nt::disk::Disk;

/// How many files are told, those with the most first.
const TOLD: usize = 40;

/// What was done, each with how often, how many bytes, and how long it took.
#[derive(Default, Clone, Copy)]
struct Done {
    times: u64,
    bytes: u64,
    long: Duration,
}

#[derive(Default)]
struct Noted {
    reads: Vec<(u64, u64)>,
    read: Done,
    written: Done,
    kept: Done,
}

pub struct Used<'a> {
    disk: &'a dyn Disk,
    noted: Mutex<Noted>,
}

impl<'a> Used<'a> {
    fn noted(&self) -> MutexGuard<'_, Noted> {
        self.noted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn new(disk: &'a dyn Disk) -> Used<'a> {
        Used {
            disk,
            noted: Mutex::default(),
        }
    }

    fn note<T>(
        &self,
        what: fn(&mut Noted) -> &mut Done,
        bytes: usize,
        does: impl FnOnce() -> T,
    ) -> T {
        let begun = Instant::now();
        let result = does();
        let long = begun.elapsed();
        let mut noted = self.noted();
        let done = what(&mut noted);
        done.times += 1;
        done.bytes += bytes as u64;
        done.long += long;
        result
    }

    /// How much was read of each file, the most first, and how often a part of it.
    fn files(&self) -> Vec<(String, u64, u64)> {
        let mut files: HashMap<String, (u64, u64)> = HashMap::new();
        for (at, len) in &self.noted().reads {
            let what = self.disk.tells(*at);
            // What a place is in, without where in it.
            let what = what.split(" from 0x").next().unwrap_or_default();
            let what = match what.starts_with("record 0x") {
                true => "the records of files",
                false => what,
            };
            let file = files.entry(what.to_owned()).or_default();
            (file.0, file.1) = (file.0 + len, file.1 + 1);
        }
        let files = files.into_iter();
        let mut files: Vec<_> = files
            .map(|(name, (len, times))| (name, len, times))
            .collect();
        files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        files
    }

    pub fn tell(&self) {
        let (read, written, kept) = {
            let noted = self.noted();
            (noted.read, noted.written, noted.kept)
        };
        println!(
            "the guest stood still {:?} for what it read, {:?} for what it wrote, and {:?} for all to be kept",
            read.long, written.long, kept.long
        );
        let files = self.files();
        println!("it read of {} files, the most of these:", files.len());
        for (name, len, times) in files.iter().take(TOLD) {
            println!("  {} KiB in {times} parts: {name}", len / 1024);
        }
        let rest: u64 = files.iter().skip(TOLD).map(|(_, len, _)| len).sum();
        println!("  {} KiB of all others", rest / 1024);
    }
}

impl Disk for Used<'_> {
    fn len(&self) -> u64 {
        self.disk.len()
    }

    fn id(&self) -> [u8; 16] {
        self.disk.id()
    }

    fn read(&self, at: u64, into: &mut [u8]) -> Result<()> {
        let len = into.len();
        self.noted().reads.push((at, len as u64));
        self.note(|noted| &mut noted.read, len, || self.disk.read(at, into))
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<()> {
        let len = bytes.len();
        self.note(
            |noted| &mut noted.written,
            len,
            || self.disk.write(at, bytes),
        )
    }

    fn keep(&self) -> Result<()> {
        self.note(|noted| &mut noted.kept, 0, || self.disk.keep())
    }

    fn forget(&self, at: u64, len: u64) -> Result<()> {
        self.disk.forget(at, len)
    }

    fn tells(&self, at: u64) -> String {
        self.disk.tells(at)
    }

    fn settings(&self) -> Option<std::result::Result<Vec<u8>, String>> {
        self.disk.settings()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk whose every 100 bytes are a file.
    struct Files;

    impl Disk for Files {
        fn len(&self) -> u64 {
            1000
        }

        fn id(&self) -> [u8; 16] {
            [0; 16]
        }

        fn read(&self, _: u64, _: &mut [u8]) -> Result<()> {
            Ok(())
        }

        fn write(&self, _: u64, _: &[u8]) -> Result<()> {
            Ok(())
        }

        fn keep(&self) -> Result<()> {
            Ok(())
        }

        fn forget(&self, _: u64, _: u64) -> Result<()> {
            Ok(())
        }

        fn tells(&self, at: u64) -> String {
            match at / 100 {
                0 => format!("record {at:#x}"),
                file => format!("file{file} from {:#x} on", at % 100),
            }
        }
    }

    #[test]
    fn w_fr8_what_was_read_is_told_by_the_file() {
        let used = Used::new(&Files);
        for (at, len) in [(1, 5), (2, 5), (100, 50), (150, 50), (300, 60)] {
            used.read(at, &mut vec![0; len]).unwrap();
        }
        used.write(100, &[1]).unwrap();
        used.keep().unwrap();
        let file = |name: &str, len, times| (name.to_owned(), len, times);
        assert_eq!(
            used.files(),
            [
                file("file1", 100, 2),
                file("file3", 60, 1),
                file("the records of files", 10, 2),
            ]
        );
        let noted = used.noted();
        assert_eq!((noted.read.times, noted.read.bytes), (5, 170));
        assert_eq!((noted.written.bytes, noted.kept.times), (1, 1));
    }
}
