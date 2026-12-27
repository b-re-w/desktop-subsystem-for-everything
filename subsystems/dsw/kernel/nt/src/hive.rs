//! The guest's settings, as they are in its files (hives of the registry), read as far as a start needs
//! them. The kernel itself gets the whole file.

use std::ops::Range;

use crate::bytes::{array, part, place, u16_at, u32_at, wide};
use crate::Result;

/// Where the cells begin in the file.
pub const CELLS: usize = 0x1000;
/// The deepest list of lists. The system makes no more than two.
const DEEPEST: u32 = 4;

const TEXT: u32 = 1;
const EXPANDING_TEXT: u32 = 2;
const NUMBER: u32 = 4;

/// A value of a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(u32),
    Other,
}

pub struct Hive<'a> {
    file: &'a [u8],
    root: usize,
}

/// A key.
#[derive(Clone, Copy)]
pub struct Key<'a> {
    file: &'a [u8],
    cell: &'a [u8],
}

fn cell(file: &[u8], at: usize) -> Option<&[u8]> {
    let at = at.checked_add(CELLS)?;
    // One in use has its length below zero.
    let len = (u32_at(file, at)? as i32).checked_neg()?;
    let len = usize::try_from(len).ok()?.checked_sub(4)?;
    part(file, at + 4, len)
}

/// A name is of units of 8 or 16 bits.
fn name(bytes: &[u8], is_short: bool) -> String {
    if is_short {
        bytes.iter().copied().map(char::from).collect()
    } else {
        wide(bytes)
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl<'a> Hive<'a> {
    pub fn read(file: &'a [u8]) -> Result<Hive<'a>> {
        if array(file, 0) != Some(*b"regf") {
            return Err("it has no settings of the system's".to_owned());
        }
        // The two numbers differ when it was not written to its end, and only its log has the rest.
        if u32_at(file, 4) != u32_at(file, 8) {
            return Err("it was not written to its end: that system did not shut down".to_owned());
        }
        let root = place(file, 36).ok_or("it is cut off")?;
        Key::at(file, root).ok_or("its first key is cut off")?;
        Ok(Hive { file, root })
    }

    /// The key at `path`, names with a `\` between them.
    pub fn key(&self, path: &str) -> Option<Key<'a>> {
        let mut key = Key::at(self.file, self.root)?;
        for part in path.split('\\').filter(|part| !part.is_empty()) {
            key = (key.keys()?.into_iter()).find(|below| same(&below.name(), part))?;
        }
        Some(key)
    }
}

impl<'a> Key<'a> {
    fn at(file: &'a [u8], at: usize) -> Option<Key<'a>> {
        let cell = cell(file, at)?;
        (array(cell, 0)? == *b"nk").then_some(Key { file, cell })
    }

    pub fn name(&self) -> String {
        let len = u16_at(self.cell, 0x48).unwrap_or(0);
        let bytes = part(self.cell, 0x4C, len.into()).unwrap_or_default();
        name(bytes, u16_at(self.cell, 2).unwrap_or(0) & 0x20 != 0)
    }

    /// Who may do what with it, as the file has it.
    pub fn rights(&self) -> Option<&'a [u8]> {
        let rights = cell(self.file, place(self.cell, 0x2C)?)?;
        part(rights, 20, place(rights, 16)?)
    }

    /// The keys right below this one.
    pub fn keys(&self) -> Option<Vec<Key<'a>>> {
        let mut found = Vec::new();
        if u32_at(self.cell, 0x14)? != 0 {
            self.below(place(self.cell, 0x1C)?, DEEPEST, &mut found)?;
        }
        Some(found)
    }

    fn below(&self, list: usize, deep: u32, into: &mut Vec<Key<'a>>) -> Option<()> {
        let list = cell(self.file, list)?;
        let kind: [u8; 2] = array(list, 0)?;
        for index in 0..usize::from(u16_at(list, 2)?) {
            match &kind {
                // Each with a part of its name, or a number made of it.
                b"lf" | b"lh" => into.push(Key::at(self.file, place(list, 4 + index * 8)?)?),
                b"li" => into.push(Key::at(self.file, place(list, 4 + index * 4)?)?),
                b"ri" => self.below(place(list, 4 + index * 4)?, deep.checked_sub(1)?, into)?,
                _ => return None,
            }
        }
        Some(())
    }

    /// The value `wanted` of this key.
    pub fn value(&self, wanted: &str) -> Option<Value> {
        let mut all = self.values()?.into_iter();
        let (_, kind, bytes) = all.find(|(name, ..)| same(name, wanted))?;
        Some(match kind {
            TEXT | EXPANDING_TEXT => Value::Text(wide(&bytes)),
            NUMBER => Value::Number(u32_at(&bytes, 0)?),
            _ => Value::Other,
        })
    }

    /// All values of this key: their names, kinds and bytes. One that cannot be read does not hide the others.
    pub fn values(&self) -> Option<Vec<(String, u32, Vec<u8>)>> {
        let count = place(self.cell, 0x24)?;
        if count == 0 {
            return Some(Vec::new());
        }
        let list = cell(self.file, place(self.cell, 0x28)?)?;
        let count = count.min(list.len() / 4);
        let read = |index: usize| self.value_at(place(list, index * 4)?);
        Some((0..count).filter_map(read).collect())
    }

    /// Where in the file the bytes of each value are, for those whose bytes are in one piece.
    pub fn places(&self) -> Option<Vec<(String, Range<usize>)>> {
        const PART: usize = 16344;
        let count = place(self.cell, 0x24)?;
        if count == 0 {
            return Some(Vec::new());
        }
        let list = cell(self.file, place(self.cell, 0x28)?)?;
        let one = |index: usize| {
            let at = place(list, index * 4)?;
            let value = cell(self.file, at).filter(|value| value.starts_with(b"vk"))?;
            let long = usize::from(u16_at(value, 2)?);
            let name = name(part(value, 20, long)?, u16_at(value, 16)? & 1 != 0);
            let len = u32_at(value, 4)?;
            // Behind the length of the cell.
            let (from, len) = match len >> 31 {
                0 => (CELLS + place(value, 8)? + 4, len as usize),
                _ => (CELLS + at + 4 + 8, (len & 0x7FFF_FFFF) as usize),
            };
            let place = from..from.checked_add(len)?;
            (len <= PART && place.end <= self.file.len()).then_some((name, place))
        };
        Some((0..count.min(list.len() / 4)).filter_map(one).collect())
    }

    fn value_at(&self, at: usize) -> Option<(String, u32, Vec<u8>)> {
        /// The longest one that is in one cell, and how long the parts of others are.
        const PART: usize = 16344;
        let value = cell(self.file, at)?;
        if array(value, 0)? != *b"vk" {
            return None;
        }
        let len = usize::from(u16_at(value, 2)?);
        let short = u16_at(value, 16)? & 1 != 0;
        let name = name(part(value, 20, len)?, short);
        let kind = u32_at(value, 12)?;
        let len = u32_at(value, 4)?;
        // Four bytes or fewer are in the place of where they would be.
        if len >> 31 != 0 {
            let len = (len & 0x7FFF_FFFF).min(4) as usize;
            return Some((name, kind, part(value, 8, len)?.to_vec()));
        }
        let len = len as usize;
        let bytes = cell(self.file, place(value, 8)?)?;
        if len <= PART || array(bytes, 0) != Some(*b"db") {
            return Some((name, kind, part(bytes, 0, len)?.to_vec()));
        }
        let parts = cell(self.file, place(bytes, 4)?)?;
        let mut whole = Vec::new();
        for index in 0..usize::from(u16_at(bytes, 2)?) {
            let some = cell(self.file, place(parts, index * 4)?)?;
            let left = len.checked_sub(whole.len())?.min(PART);
            whole.extend(part(some, 0, left)?);
        }
        (whole.len() == len).then_some((name, kind, whole))
    }

    pub fn text(&self, name: &str) -> Option<String> {
        match self.value(name)? {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn number(&self, name: &str) -> Option<u32> {
        match self.value(name)? {
            Value::Number(number) => Some(number),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::hive::{file, Key as Made, Value as Has};

    fn settings() -> Vec<u8> {
        let key = |name, values, keys| Made { name, values, keys };
        let about = key(
            "CurrentVersion",
            vec![
                ("CurrentBuildNumber", Has::Text("26300")),
                ("DisplayVersion", Has::Text("26H2")),
                ("UBR", Has::Number(7)),
            ],
            vec![],
        );
        let maker = vec![
            key("A", vec![], vec![]),
            key("Windows NT", vec![], vec![about]),
            key("Z", vec![], vec![]),
        ];
        file(&key("ROOT", vec![], vec![key("Microsoft", vec![], maker)]))
    }

    #[test]
    fn w_fr3_the_release_of_an_installed_system_is_read_from_its_settings() {
        let file = settings();
        let hive = Hive::read(&file).unwrap();
        assert_eq!(crate::release::of(&hive).unwrap().name, "26H2");
        let about = hive.key(r"microsoft\WINDOWS NT\CurrentVersion").unwrap();
        assert_eq!((about.number("ubr"), about.text("UBR")), (Some(7), None));
        assert!(about.value("Other").is_none() && hive.key(r"Microsoft\B").is_none());
        let names: Vec<_> = (hive.key("Microsoft").unwrap().keys().unwrap().iter())
            .map(Key::name)
            .collect();
        assert_eq!(names, ["A", "Windows NT", "Z"]);
    }

    #[test]
    fn x_nfr7_settings_that_are_cut_off_or_wrong_are_an_error() {
        let whole = settings();
        for len in (0..whole.len()).step_by(4) {
            let _ = Hive::read(&whole[..len]).map(|hive| crate::release::of(&hive));
        }
        for at in (12..whole.len()).step_by(4) {
            for word in [u32::MAX, 0x8000_0000, 0x20] {
                let mut wrong = whole.clone();
                wrong[at..at + 4].copy_from_slice(&word.to_le_bytes());
                let _ = Hive::read(&wrong).map(|hive| crate::release::of(&hive));
            }
        }
        let mut open = whole;
        open[4] += 1;
        let why = Hive::read(&open).err().unwrap();
        assert!(why.contains("did not shut down"), "{why}");
    }
}
