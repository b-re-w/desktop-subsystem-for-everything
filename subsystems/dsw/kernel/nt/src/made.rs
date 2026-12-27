//! Settings of our own (hives of the registry), for a guest that is started from files without any.
//!
//! They have what the kernel's start asks for and nothing else: which set of settings holds, the tables of
//! letters, and the lists of drivers, which are empty. They say nothing of any computer or user.

use crate::hive::CELLS;
use crate::release::Release;

/// What a value holds.
enum Holds<'a> {
    Text(&'a str),
    Number(u32),
}

/// A key, with its values and the keys below it, both in the order of their names.
struct Key<'a> {
    name: &'a str,
    values: Vec<(&'a str, Holds<'a>)>,
    keys: Vec<Key<'a>>,
}

fn key<'a>(name: &'a str, values: Vec<(&'a str, Holds<'a>)>, keys: Vec<Key<'a>>) -> Key<'a> {
    Key { name, values, keys }
}

use Holds::{Number, Text};

/// The hive `SYSTEM`. The letters are those of a system in English until the guest has its user's.
pub fn system() -> Vec<u8> {
    let pages = vec![
        ("1252", Text("c_1252.nls")),
        ("437", Text("c_437.nls")),
        ("ACP", Text("1252")),
        ("OEMCP", Text("437")),
    ];
    let language = vec![("Default", Text("0409")), ("InstallLanguage", Text("0409"))];
    let nls = vec![
        key("CodePage", pages, vec![]),
        key("Language", language, vec![]),
    ];
    let kind = vec![("ProductType", Text("WinNT"))];
    let memory = key("Memory Management", vec![], vec![]);
    let control = vec![
        key("Nls", vec![], nls),
        key("ProductOptions", kind, vec![]),
        key("Session Manager", vec![], vec![memory]),
        // The firmware's clock has the time of Greenwich.
        key(
            "TimeZoneInformation",
            vec![("RealTimeIsUniversal", Number(1))],
            vec![],
        ),
    ];
    let set = vec![
        key("Control", vec![], control),
        key("Enum", vec![], vec![]),
        key("Services", vec![], vec![]),
    ];
    let select = vec![
        ("Current", Number(1)),
        ("Default", Number(1)),
        ("Failed", Number(0)),
        ("LastKnownGood", Number(1)),
    ];
    let sets = vec![
        key("ControlSet001", vec![], set),
        key("Select", select, vec![]),
    ];
    file("SYSTEM", &key("ROOT", vec![], sets))
}

/// The hive `SOFTWARE` of a system that is `release`.
pub fn software(release: &Release) -> Vec<u8> {
    let build = release.build.to_string();
    let about = vec![
        ("CurrentBuildNumber", Text(&build)),
        ("DisplayVersion", Text(release.name)),
    ];
    let system = key(
        "Windows NT",
        vec![],
        vec![key("CurrentVersion", about, vec![])],
    );
    let maker = key("Microsoft", vec![], vec![system]);
    file("SOFTWARE", &key("ROOT", vec![], vec![maker]))
}

/// No place in the file.
const NOWHERE: u32 = u32::MAX;
/// The length of what the cells' stretch of the file begins with.
const HEAD: usize = 32;

/// The file as it is written: the stretch of cells.
struct Cells(Vec<u8>);

impl Cells {
    /// Puts a cell behind the others, and gives its place.
    fn add(&mut self, bytes: &[u8]) -> u32 {
        let at = self.0.len();
        let len = (bytes.len() + 4).next_multiple_of(8);
        self.0.extend((-(len as i32)).to_le_bytes());
        self.0.extend(bytes);
        self.0.resize(at + len, 0);
        at as u32
    }

    /// Changes a word of the cell at `cell`.
    fn put(&mut self, cell: u32, at: usize, word: u32) {
        put(&mut self.0, cell as usize + 4 + at, word);
    }
}

fn put(bytes: &mut [u8], at: usize, word: u32) {
    bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
}

/// Who may use a key: the system and its administrators everything, and everybody else reads.
fn rights() -> Vec<u8> {
    const SYSTEM: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
    const ADMINISTRATORS: &[u8] = &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 32, 2, 0, 0];
    const EVERYBODY: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    const ALL: u32 = 0xF003F;
    const READ: u32 = 0x20019;
    let mut rules = Vec::new();
    for (who, may) in [(SYSTEM, ALL), (ADMINISTRATORS, ALL), (EVERYBODY, READ)] {
        // A rule that allows, for the keys below as well.
        rules.extend([0, 2]);
        rules.extend((8 + who.len() as u16).to_le_bytes());
        rules.extend(may.to_le_bytes());
        rules.extend(who);
    }
    let list = 20 + ADMINISTRATORS.len() + SYSTEM.len();
    let mut bytes = vec![1, 0];
    // It has a list, and its parts are found by their places in it.
    bytes.extend(0x8004u16.to_le_bytes());
    for at in [20, 20 + ADMINISTRATORS.len(), 0, list] {
        bytes.extend((at as u32).to_le_bytes());
    }
    bytes.extend(ADMINISTRATORS);
    bytes.extend(SYSTEM);
    bytes.extend([2, 0]);
    bytes.extend((8 + rules.len() as u16).to_le_bytes());
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(rules);
    bytes
}

fn add_value(cells: &mut Cells, name: &str, holds: &Holds) -> u32 {
    let (kind, len, at) = match holds {
        // A number is in the place of where it would be.
        Number(number) => (4, 4 | 1 << 31, *number),
        Text(text) => {
            let units = text.encode_utf16().chain([0]);
            let bytes: Vec<u8> = units.flat_map(u16::to_le_bytes).collect();
            (1, bytes.len() as u32, cells.add(&bytes))
        }
    };
    let mut bytes = b"vk".to_vec();
    bytes.extend((name.len() as u16).to_le_bytes());
    for word in [len, at, kind, 1] {
        bytes.extend(u32::to_le_bytes(word));
    }
    bytes.extend(name.as_bytes());
    cells.add(&bytes)
}

fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// Adds `it` and all below it. How many keys that were is counted in `count`.
fn add_key(cells: &mut Cells, it: &Key, above: u32, rights: u32, count: &mut u32) -> u32 {
    let is_first = above == NOWHERE;
    *count += 1;
    let mut bytes = vec![0; 0x4C];
    bytes[..2].copy_from_slice(b"nk");
    // Its name is of units of 8 bits. The first key of a file cannot be removed.
    bytes[2] = if is_first { 0x2C } else { 0x20 };
    put(&mut bytes, 0x10, if is_first { 0 } else { above });
    put(&mut bytes, 0x14, it.keys.len() as u32);
    put(&mut bytes, 0x24, it.values.len() as u32);
    for list in [0x1C, 0x20, 0x28, 0x30] {
        put(&mut bytes, list, NOWHERE);
    }
    put(&mut bytes, 0x2C, rights);
    // How long the longest names are, in units of 16 bits, and the longest value.
    let longest = |lens: &mut dyn Iterator<Item = usize>| 2 * lens.max().unwrap_or(0) as u32;
    let keys = longest(&mut it.keys.iter().map(|key| key.name.len()));
    put(&mut bytes, 0x34, keys);
    let values = longest(&mut it.values.iter().map(|(name, _)| name.len()));
    put(&mut bytes, 0x3C, values);
    let mut lens = it.values.iter().map(|(_, holds)| match holds {
        Text(text) => text.encode_utf16().count() + 1,
        Number(_) => 2,
    });
    put(&mut bytes, 0x40, longest(&mut lens));
    bytes[0x48..0x4A].copy_from_slice(&(it.name.len() as u16).to_le_bytes());
    bytes.extend(it.name.as_bytes());
    let at = cells.add(&bytes);

    if !it.keys.is_empty() {
        let mut list = b"lh".to_vec();
        list.extend((it.keys.len() as u16).to_le_bytes());
        for below in &it.keys {
            let place = add_key(cells, below, at, rights, count);
            let name = below.name.bytes().map(|letter| letter.to_ascii_uppercase());
            let number = name.fold(0u32, |sum, letter| {
                sum.wrapping_mul(37).wrapping_add(letter.into())
            });
            list.extend(words(&[place, number]));
        }
        let list = cells.add(&list);
        cells.put(at, 0x1C, list);
    }
    if !it.values.is_empty() {
        let values: Vec<u32> = (it.values.iter())
            .map(|(name, holds)| add_value(cells, name, holds))
            .collect();
        let list = cells.add(&words(&values));
        cells.put(at, 0x28, list);
    }
    at
}

/// The hive called `name` whose first key is `first`.
fn file(name: &str, first: &Key) -> Vec<u8> {
    let mut cells = Cells(vec![0; HEAD]);
    cells.0[..4].copy_from_slice(b"hbin");
    let rights = rights();
    let mut bytes = b"sk\0\0".to_vec();
    bytes.extend(words(&[0, 0, 0, rights.len() as u32]));
    bytes.extend(rights);
    let rights = cells.add(&bytes);
    let mut count = 0;
    let first = add_key(&mut cells, first, NOWHERE, rights, &mut count);
    // The only one of its kind is before and behind itself, and every key has it.
    for (at, word) in [(4, rights), (8, rights), (12, count)] {
        cells.put(rights, at, word);
    }
    // What is left of the last page is a cell that nothing uses.
    let used = cells.0.len();
    let len = (used + 8).next_multiple_of(CELLS);
    cells.0.resize(len, 0);
    put(&mut cells.0, used, (len - used) as u32);
    put(&mut cells.0, 8, len as u32);

    let mut file = vec![0; CELLS];
    file[..4].copy_from_slice(b"regf");
    // Written to its end once, in the form 1.5, with what is in use from `first` on.
    for (at, word) in [
        (4, 1),
        (8, 1),
        (20, 1),
        (24, 5),
        (32, 1),
        (36, first),
        (40, len as u32),
        (44, 1),
    ] {
        put(&mut file, at, word);
    }
    for (index, unit) in name.encode_utf16().enumerate() {
        file[48 + index * 2..][..2].copy_from_slice(&unit.to_le_bytes());
    }
    let sum = file[..508].chunks_exact(4).fold(0, |sum, word| {
        sum ^ u32::from_le_bytes([word[0], word[1], word[2], word[3]])
    });
    // These two stand for others.
    let sum = match sum {
        0 => 1,
        u32::MAX => u32::MAX - 1,
        sum => sum,
    };
    put(&mut file, 508, sum);
    file.extend(cells.0);
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{part, place, u32_at};
    use crate::hive::Hive;
    use crate::release;

    #[test]
    fn w_fr4_the_settings_of_our_own_say_what_the_start_asks_for() {
        let system = system();
        let hive = Hive::read(&system).unwrap();
        let select = hive.key("Select").unwrap();
        assert_eq!(select.number("Current"), Some(1));
        let pages = hive.key(r"ControlSet001\Control\Nls\CodePage").unwrap();
        let number = pages.text("ACP").unwrap();
        assert_eq!(pages.text(&number).as_deref(), Some("c_1252.nls"));
        assert!(hive
            .key(r"ControlSet001\Services")
            .unwrap()
            .keys()
            .unwrap()
            .is_empty());
        for one in release::SUPPORTED {
            let software = software(one);
            assert_eq!(release::of(&Hive::read(&software).unwrap()), Ok(*one));
        }
    }

    #[test]
    fn w_fr4_every_cell_of_the_settings_follows_the_one_before() {
        for file in [system(), software(&release::SUPPORTED[0])] {
            assert_eq!(file.len() % CELLS, 0);
            assert_eq!(place(&file, 40).unwrap(), file.len() - CELLS);
            let sum = (0..127).fold(0, |sum, at| sum ^ u32_at(&file, at * 4).unwrap());
            assert_eq!(u32_at(&file, 508), Some(sum));
            let cells = &file[CELLS..];
            let (mut at, mut keys, mut said) = (HEAD, 0, 0);
            while at < cells.len() {
                let len = u32_at(cells, at).unwrap() as i32;
                assert!(len != 0 && len % 8 == 0);
                match part(cells, at + 4, 2).unwrap() {
                    b"nk" => keys += 1,
                    b"sk" => said = u32_at(cells, at + 4 + 12).unwrap(),
                    _ => {}
                }
                at += len.unsigned_abs() as usize;
            }
            assert_eq!((at, keys), (cells.len(), said));
        }
    }
}
