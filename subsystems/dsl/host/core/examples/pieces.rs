//! Makes the list of the pieces of a distribution's disk from its publisher's squashfs, for DSL's release:
//!
//! ```text
//! pieces of <squashfs> <list>       makes the list, and says the SHA-256 of the squashfs
//! pieces disk <squashfs> <list> <disk>   writes all of the disk, for who compares it with the squashfs
//! pieces first <system> <list>      notes in it which pieces are there in the folder of a system that
//!                                   started once with this list, which are those a first start reads
//! ```
//!
//! Anybody who runs the first on the same image gets the same list.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use dsl_host_core::image::comes::{Ahead, Disk};
use dsl_host_core::kernel::SYSTEM_FILE;
use dsl_host_core::system_pieces::List;
use dsx_files::features::Features;
use dsx_files::pieces::Pieces;
use sha2::{Digest, Sha256};

fn main() -> io::Result<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (list, path) = match words[..] {
        ["of", image, path] => {
            let mut file = std::fs::File::open(image)?;
            let mut sum = Sha256::new();
            io::copy(&mut file, &mut Writes(&mut sum))?;
            let sum: String = sum
                .finalize()
                .iter()
                .map(|it| format!("{it:02x}"))
                .collect();
            println!("{sum}");
            (List::of(sum, Arc::new(Mutex::new(file)))?, path)
        }
        ["disk", image, list, path] => {
            let image = Arc::new(Mutex::new(std::fs::File::open(image)?));
            let list = List::read(&std::fs::read(list)?)?;
            let places = Features::open(list.features)?.places()?;
            let disk = Disk::of(Ahead::of(image)?, Some(&places))?;
            return io::copy(&mut disk.whole(), &mut std::fs::File::create(path)?).map(drop);
        }
        ["first", system, path] => {
            let mut list = List::read(&std::fs::read(path)?)?;
            let system = Path::new(system).join(SYSTEM_FILE);
            let here = Pieces::open(&system, &list.sums.sum())?.here();
            list.first = (0..list.sums.count()).filter(|&it| here.has(it)).collect();
            println!("{} of {} pieces", list.first.len(), list.sums.count());
            (list, path)
        }
        _ => {
            eprintln!("usage: pieces of <squashfs> <list> | pieces disk <squashfs> <list> <disk> | pieces first <system> <list>");
            std::process::exit(2);
        }
    };
    std::fs::write(path, list.bytes())
}

struct Writes<'a>(&'a mut Sha256);

impl io::Write for Writes<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
