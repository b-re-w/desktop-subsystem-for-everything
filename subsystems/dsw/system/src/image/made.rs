//! An image of the tests' own, as the system's maker gives them: a disk of a DVD with a file of systems.

use std::collections::BTreeMap;

use sha1::{Digest, Sha1};

use super::lzx::{tests::pack, unpack, CHUNK};
use super::wim::TEST_MARKS;

const SECTOR: usize = 2048;
/// Where the files of the disk begin.
const FIRST: usize = 300;

type Files = Vec<(&'static str, Vec<u8>)>;

/// A file of large letters that has each letter be its own (`l_intl.nls`).
pub fn letters() -> Vec<u8> {
    // Three steps that all lead on to the same place, and nothing that is added there.
    let mut table = vec![256u16; 256];
    table.extend([272; 16]);
    table.extend([0; 16]);
    let file = [1, table.len() as u16 + 1].into_iter().chain(table);
    file.flat_map(u16::to_le_bytes).collect()
}

/// A file of more than one part, of which each can be packed.
pub fn long() -> Vec<u8> {
    let letters = (0..CHUNK + 5000).map(|at| (at % 256 * 5 + at / 4000) % 200);
    letters.map(|letter| letter as u8).collect()
}

fn put(bytes: &mut [u8], at: usize, from: &[u8]) {
    bytes[at..at + from.len()].copy_from_slice(from);
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn words(all: &[usize]) -> Vec<u8> {
    let words = all.iter().map(|word| *word as u32);
    words.flat_map(u32::to_le_bytes).collect()
}

/// The systems, each by what it calls itself.
pub fn image(systems: &[(&str, Files)]) -> Vec<u8> {
    disk(&installed(systems))
}

/// What is stored of one thing: its place, and its length there and unpacked.
fn stored(marks: u8, len: usize, at: usize, whole: usize) -> Vec<u8> {
    let first = len as u64 | u64::from(marks) << 56;
    [first, at as u64, whole as u64]
        .map(u64::to_le_bytes)
        .concat()
}

/// What is in a folder: folders, and files by their sums.
#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: BTreeMap<String, [u8; 20]>,
}

impl Folder {
    fn add(&mut self, path: &str, sum: [u8; 20]) {
        match path.split_once('/') {
            None => {
                self.files.insert(path.to_owned(), sum);
            }
            Some((folder, rest)) => {
                let below = self.folders.entry(folder.to_owned());
                below.or_default().add(rest, sum);
            }
        }
    }

    /// Puts the list of what is here behind `to`, then what is below. Where it is.
    fn write(&self, to: &mut Vec<u8>) -> usize {
        let begin = to.len();
        for (name, sum) in &self.files {
            to.extend(entry(name, false, *sum));
        }
        let mut places = Vec::new();
        for (name, below) in &self.folders {
            places.push((to.len(), below));
            to.extend(entry(name, true, [0; 20]));
        }
        to.extend([0; 8]);
        for (at, below) in places {
            let list = below.write(to);
            put(to, at + 16, &(list as u64).to_le_bytes());
        }
        begin
    }
}

fn entry(name: &str, is_folder: bool, sum: [u8; 20]) -> Vec<u8> {
    let name = wide(name);
    let mut entry = vec![0; 102];
    entry.extend(&name);
    entry.extend([0; 2]);
    let len = entry.len() as u64;
    put(&mut entry, 0, &len.to_le_bytes());
    let marks: u32 = if is_folder { 0x10 } else { 0x20 };
    put(&mut entry, 8, &marks.to_le_bytes());
    put(&mut entry, 64, &sum);
    put(&mut entry, 100, &(name.len() as u16).to_le_bytes());
    entry.resize(entry.len().next_multiple_of(8), 0);
    entry
}

/// `bytes` in parts, each packed where that makes it shorter.
fn packed(bytes: &[u8]) -> Vec<u8> {
    let (mut places, mut parts) = (Vec::new(), Vec::new());
    for part in bytes.chunks(CHUNK) {
        if !parts.is_empty() {
            places.extend((parts.len() as u32).to_le_bytes());
        }
        let packed = pack(part);
        // What looks like a call in a program is packed otherwise, which the packer of the tests does not do.
        let is_whole = unpack(&packed, part.len()).as_deref() == Some(part);
        parts.extend_from_slice(if packed.len() < part.len() && is_whole {
            &packed
        } else {
            part
        });
    }
    [places, parts].concat()
}

/// The file with the systems.
fn installed(systems: &[(&str, Files)]) -> Vec<u8> {
    let (kind, is_tree, is_packed) = TEST_MARKS;
    let mut file = vec![0; 208];
    let mut list = Vec::new();
    let mut add = |file: &mut Vec<u8>, bytes: &[u8], marks: u8| {
        let sum: [u8; 20] = Sha1::digest(bytes).into();
        let packed = packed(bytes);
        let place = stored(marks | is_packed, packed.len(), file.len(), bytes.len());
        file.extend(packed);
        list.extend(place);
        list.extend([1, 0, 1, 0, 0, 0]);
        list.extend(sum);
        sum
    };
    let mut xml = "\u{feff}<WIM>".to_owned();
    for (index, (id, files)) in (1..).zip(systems) {
        let mut folders = Folder::default();
        for (path, bytes) in files {
            // An empty file is stored nowhere.
            let sum = match bytes.is_empty() {
                true => [0; 20],
                false => add(&mut file, bytes, 0),
            };
            folders.add(path, sum);
        }
        // The rules of who may use what, of which there are none, and the first folder.
        let mut tree = words(&[8, 0]);
        tree.extend(entry("", true, [0; 20]));
        tree.extend([0; 8]);
        let below = folders.write(&mut tree) as u64;
        put(&mut tree, 8 + 16, &below.to_le_bytes());
        add(&mut file, &tree, is_tree);
        xml += &format!(
            "<IMAGE INDEX=\"{index}\"><WINDOWS><EDITIONID>{id}</EDITIONID></WINDOWS>\
             <NAME>System {id}</NAME></IMAGE>"
        );
    }
    let xml = wide(&(xml + "</WIM>"));
    for (at, bytes) in [(48, &list), (72, &xml)] {
        let place = stored(0, bytes.len(), file.len(), bytes.len());
        put(&mut file, at, &place);
        file.extend(bytes);
    }
    put(&mut file, 0, b"MSWIM\0\0\0");
    for (at, word) in [(16, kind as usize), (20, CHUNK), (40, 0x1_0001)] {
        put(&mut file, at, &words(&[word]));
    }
    file
}

/// What a sector says, by the places in it.
type Says = Vec<(usize, Vec<u8>)>;

/// A file's own sector: whether it is a folder, how long it is, and the list of its stretches in `form`.
fn own(is_folder: bool, len: usize, form: u8, list: Vec<u8>) -> Says {
    vec![
        (27, vec![if is_folder { 4 } else { 5 }]),
        (34, vec![form]),
        (56, words(&[len])),
        (172, words(&[list.len()])),
        (176, list),
    ]
}

/// A name in a folder, of the file whose own sector is `at`.
fn name(marks: u8, at: usize, name: &[u8]) -> Vec<u8> {
    let mut entry = vec![0; 38];
    put(&mut entry, 0, &257u16.to_le_bytes());
    (entry[18], entry[19]) = (marks, name.len() as u8);
    put(&mut entry, 24, &words(&[at]));
    entry.extend(name);
    entry.resize(entry.len().next_multiple_of(4), 0);
    entry
}

/// A disk with `systems` as the file `sources/install.wim`, in two stretches.
fn disk(systems: &[u8]) -> Vec<u8> {
    const SYSTEMS: usize = 10;
    let half = (systems.len() / 2).next_multiple_of(SECTOR);
    let mut disk = vec![0; (FIRST + SYSTEMS) * SECTOR];
    disk.extend(systems);
    disk.resize(disk.len().next_multiple_of(SECTOR), 0);
    let mut sector = |at: usize, kind: u16, says: &Says| {
        put(&mut disk, at * SECTOR, &kind.to_le_bytes());
        for (place, bytes) in says {
            put(&mut disk, at * SECTOR + place, bytes);
        }
    };
    sector(256, 2, &vec![(16, words(&[4 * SECTOR, 257]))]);
    sector(257, 1, &vec![]);
    let volume = vec![
        (212, words(&[SECTOR])),
        (252, words(&[0])),
        (268, words(&[1])),
        (440, vec![1, 6]),
    ];
    sector(258, 6, &volume);
    sector(259, 5, &vec![(188, words(&[FIRST]))]);
    sector(260, 8, &vec![]);
    sector(FIRST, 256, &vec![(404, words(&[1]))]);
    // The names of the first folder are in its own sector: the folder above, one that was removed, and
    // the one with the systems. Those of the second are elsewhere, with units of 16 bits.
    let first = [
        name(0b1010, 1, b""),
        name(0b110, 9, b"\x08sources"),
        name(0b10, 2, b"\x08Sources"),
    ]
    .concat();
    sector(FIRST + 1, 261, &own(true, first.len(), 3, first));
    let mut install = vec![16];
    install.extend("install.wim".encode_utf16().flat_map(u16::to_be_bytes));
    let second = [name(0b1010, 1, b""), name(0, 4, &install)].concat();
    let list = words(&[second.len(), 3]);
    sector(FIRST + 2, 261, &own(true, second.len(), 0, list));
    sector(FIRST + 3, 257, &vec![(0, second)]);
    let parts = [half, SYSTEMS, systems.len() - half, SYSTEMS + half / SECTOR];
    let list = words(&parts);
    sector(FIRST + 4, 261, &own(false, systems.len(), 0, list));
    disk
}
