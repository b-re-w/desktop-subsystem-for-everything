//! A program file of the tests' own: code, data, and the lists that a linker writes.

use crate::pe::NO_COOKIE;

/// Where the code and the data are in the image. The addresses of what is imported are first in the
/// data, those of one library after the other, each library's with a zero behind them.
pub const CODE: u32 = 0x1000;
pub const DATA: u32 = 0x2000;
const LISTS: u32 = 0x3000;
const ADDRESSES: u32 = 0x4000;
const LEN: u32 = 0x5000;
/// How the parts lie in the file.
const GRAIN: usize = 0x200;

/// What is given under a name.
pub enum Gives {
    At(u32),
    Of(&'static str),
}

#[derive(Default)]
pub struct Program {
    pub base: u64,
    pub code: Vec<u8>,
    /// What is in the data, behind the addresses of the imports.
    pub data: Vec<(u32, Vec<u8>)>,
    /// The places of addresses in the image.
    pub addresses: Vec<u32>,
    pub imports: Vec<(&'static str, Vec<&'static str>)>,
    pub exports: Vec<(&'static str, Gives)>,
    /// Which file of symbols belongs to it.
    pub symbols: Option<[u8; 16]>,
    /// Where in the image its cookie is.
    pub cookie: Option<u32>,
    /// The list of functions to choose from.
    pub choices: Vec<u8>,
}

fn put(bytes: &mut [u8], at: usize, from: &[u8]) {
    bytes[at..at + from.len()].copy_from_slice(from);
}

fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The part with the lists, filled from its beginning.
struct Lists(Vec<u8>);

impl Lists {
    fn add(&mut self, bytes: &[u8]) -> u32 {
        self.0.resize(self.0.len().next_multiple_of(8), 0);
        let at = LISTS + self.0.len() as u32;
        self.0.extend(bytes);
        at
    }

    fn text(&mut self, text: &str) -> u32 {
        self.add(&[text.as_bytes(), &[0]].concat())
    }
}

impl Program {
    pub fn file(&self) -> Vec<u8> {
        let mut data = vec![0; 0x1000];
        let mut lists = Lists(Vec::new());
        let mut directories = [0u32; 32];
        let mut say = |number: usize, at: u32, len: usize| {
            directories[number * 2..][..2].copy_from_slice(&[at, len as u32]);
        };

        let mut described = Vec::new();
        let mut first = 0;
        for (library, names) in &self.imports {
            let mut thunks: Vec<u64> = names
                .iter()
                .map(|name| match name.strip_prefix('#') {
                    Some(number) => 1 << 63 | number.parse::<u64>().unwrap(),
                    None => lists.add(&[&[0, 0], name.as_bytes(), &[0]].concat()).into(),
                })
                .collect();
            thunks.push(0);
            let thunks: Vec<u8> = thunks.iter().flat_map(|one| one.to_le_bytes()).collect();
            put(&mut data, first, &thunks);
            let (names, library) = (lists.add(&thunks), lists.text(library));
            described.extend(words(&[names, 0, 0, library, DATA + first as u32]));
            first += thunks.len();
        }
        if !described.is_empty() {
            described.extend([0; 20]);
            say(1, lists.add(&described), described.len());
        }
        for (at, bytes) in &self.data {
            put(&mut data, *at as usize, bytes);
        }

        if !self.exports.is_empty() {
            let count = self.exports.len() as u32;
            // Texts first: what is another library's is a text inside the list.
            let begin = lists.add(&[0; 40]);
            let mut exports: Vec<&(&str, Gives)> = self.exports.iter().collect();
            exports.sort_by_key(|(name, _)| *name);
            let places: Vec<u32> = (exports.iter())
                .map(|(_, gives)| match gives {
                    Gives::At(at) => *at,
                    Gives::Of(other) => lists.text(other),
                })
                .collect();
            let names: Vec<u32> = (exports.iter()).map(|(name, _)| lists.text(name)).collect();
            let numbers: Vec<u8> = (0..count as u16).flat_map(u16::to_le_bytes).collect();
            let places = lists.add(&words(&places));
            let names = lists.add(&words(&names));
            let numbers = lists.add(&numbers);
            // The numbers of its exports begin at 1.
            let list = words(&[1, count, count, places, names, numbers]);
            put(&mut lists.0, (begin - LISTS) as usize + 16, &list);
            let len = LISTS as usize + lists.0.len() - begin as usize;
            say(0, begin, len);
        }
        if let Some(id) = self.symbols {
            let told = [&b"RSDS"[..], &id, &1u32.to_le_bytes(), b"own.pdb\0"].concat();
            let at = lists.add(&told);
            let entry = words(&[0, 0, 0, 2, told.len() as u32, at, 0]);
            say(6, lists.add(&entry), entry.len());
        }
        let mut addresses = self.addresses.clone();
        if self.cookie.is_some() || !self.choices.is_empty() {
            const TOLD: usize = 0xE8;
            let mut told = vec![0; TOLD];
            put(&mut told, 0, &(TOLD as u32).to_le_bytes());
            if !self.choices.is_empty() {
                let at = lists.add(&self.choices) - LISTS;
                put(&mut told, 0xE0, &at.to_le_bytes());
                // The lists are in the third section.
                put(&mut told, 0xE4, &3u16.to_le_bytes());
            }
            if let Some(cookie) = self.cookie {
                put(
                    &mut data,
                    (cookie - DATA) as usize,
                    &NO_COOKIE.to_le_bytes(),
                );
                put(
                    &mut told,
                    88,
                    &(self.base + u64::from(cookie)).to_le_bytes(),
                );
            }
            let at = lists.add(&told);
            if self.cookie.is_some() {
                addresses.push(at + 88);
            }
            say(10, at, told.len());
        }
        let mut entries: Vec<u8> = (addresses.iter())
            .flat_map(|at| {
                let entry = (10u16 << 12) | (at & 0xFFF) as u16;
                [
                    &(at & !0xFFF).to_le_bytes()[..],
                    &12u32.to_le_bytes(),
                    &entry.to_le_bytes(),
                    &[0, 0],
                ]
                .concat()
            })
            .collect();
        if entries.is_empty() {
            entries = words(&[0, 8]);
        }
        say(5, ADDRESSES, entries.len());

        const RUN: u32 = 0x6000_0020;
        const READ: u32 = 0x4000_0040;
        const WRITE: u32 = 0xC000_0040;
        let sections = [
            (&b".text"[..], CODE, &self.code, RUN),
            (b".data", DATA, &data, WRITE),
            (b".rdata", LISTS, &lists.0, READ),
            (b".reloc", ADDRESSES, &entries, READ),
        ];
        let mut file = vec![0; 2 * GRAIN];
        put(&mut file, 0, b"MZ");
        const HEAD: usize = 0x80;
        put(&mut file, 0x3C, &words(&[HEAD as u32]));
        put(&mut file, HEAD, b"PE\0\0");
        put(&mut file, HEAD + 4, &0x8664u16.to_le_bytes());
        put(&mut file, HEAD + 6, &(sections.len() as u16).to_le_bytes());
        put(&mut file, HEAD + 20, &240u16.to_le_bytes());
        const OPTIONS: usize = HEAD + 24;
        put(&mut file, OPTIONS, &0x20Bu16.to_le_bytes());
        put(&mut file, OPTIONS + 16, &words(&[CODE]));
        put(&mut file, OPTIONS + 24, &self.base.to_le_bytes());
        put(&mut file, OPTIONS + 32, &words(&[0x1000, GRAIN as u32]));
        put(&mut file, OPTIONS + 56, &words(&[LEN, 2 * GRAIN as u32]));
        put(&mut file, OPTIONS + 108, &words(&[16]));
        put(&mut file, OPTIONS + 112, &words(&directories));
        for (index, (name, at, bytes, flags)) in sections.into_iter().enumerate() {
            assert!(bytes.len() <= 0x1000);
            let header = OPTIONS + 240 + index * 40;
            let from = file.len() as u32;
            let has = bytes.len().next_multiple_of(GRAIN);
            put(&mut file, header, name);
            let places = words(&[bytes.len() as u32, at, has as u32, from]);
            put(&mut file, header + 8, &places);
            put(&mut file, header + 36, &words(&[flags]));
            file.extend(bytes);
            file.resize(from as usize + has, 0);
        }
        file
    }
}
