//! Makes the list of the pieces of a distribution's disk from its publisher's squashfs, for DSL's release:
//!
//! ```text
//! pieces <squashfs> <the list to make>
//! ```
//!
//! It says the SHA-256 of the squashfs, for whoever compares it with the sum that the publisher signed, and
//! that of the list, by which DSL knows it. Anybody who runs it on the same image gets the same list.

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dsl_host_core::image::comes::{Ahead, Disk};
use dsx_files::pieces::Sums;
use sha2::{Digest, Sha256};

fn hex(sum: &[u8]) -> String {
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn main() -> io::Result<()> {
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [image, list] = paths.as_slice() else {
        eprintln!("usage: pieces <squashfs> <the list to make>");
        std::process::exit(2);
    };
    let mut file = File::open(image)?;
    let (mut sum, mut some) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut some)? {
            0 => break,
            length => sum.update(&some[..length]),
        }
    }
    println!("image {} {}", hex(&sum.finalize()), file.metadata()?.len());
    let disk = Disk::of(Ahead::of(Arc::new(Mutex::new(file)))?)?;
    let sums = Sums::of(&mut disk.whole())?;
    std::fs::write(list, sums.bytes())?;
    println!(
        "pieces {} {} {}",
        hex(&sums.sum()),
        sums.count(),
        disk.length()
    );
    Ok(())
}
