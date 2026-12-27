//! The structures of the kernel, out of the file of symbols that its maker gives with each build (PDB).
//!
//! What the loader hands the kernel is laid out as that one build has it. So nothing of it is written
//! down here: the names of the fields are asked for, and the file says where each is. The form of
//! the file is the one its maker published (`microsoft-pdb`).

use crate::bytes::{array, part, place, text, u16_at, u32_at, u64_at};
use crate::Result;
use std::collections::BTreeMap;

pub(crate) const MAGIC: &[u8] = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0";

/// The stream that says which file it is, and that with the types.
const ABOUT: usize = 1;
const TYPES: usize = 2;

// The kinds of records of types.
const FIELDS: u16 = 0x1203;
const CLASS: u16 = 0x1504;
const STRUCTURE: u16 = 0x1505;
const NUMBERS: u16 = 0x1507;
/// A structure is only named here, and is laid out elsewhere in the file.
const ONLY_NAMED: u16 = 1 << 7;
// The kinds of entries in a list of fields.
const BASE: u16 = 0x1400;
const MORE_FIELDS: u16 = 0x1404;
const NUMBERED: u16 = 0x1502;
const MEMBER: u16 = 0x150D;
const STATIC_MEMBER: u16 = 0x150E;
const NESTED: u16 = 0x1510;

/// A structure: how long it is, and where each of its fields begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub name: String,
    pub len: usize,
    pub fields: BTreeMap<String, usize>,
}

impl Layout {
    pub fn field(&self, name: &str) -> Result<usize> {
        self.fields
            .get(name)
            .copied()
            .ok_or_else(|| format!("this kernel's {} has no {name}", self.name))
    }
}

pub struct Symbols {
    /// Which build it belongs to, as the program file says it too.
    pub id: [u8; 16],
    types: Vec<u8>,
    /// Where the record of each type begins in `types`.
    records: Vec<usize>,
    /// The number of the first type.
    first: u32,
}

/// A stream of the file: its blocks' numbers, and how long it is.
struct Stream {
    blocks: Vec<u8>,
    len: usize,
}

impl Symbols {
    pub fn read(file: &[u8]) -> Result<Symbols> {
        if !file.starts_with(MAGIC) {
            return Err("it is no file of symbols".to_owned());
        }
        Symbols::of(file).ok_or_else(|| "it is cut off or of a new form".to_owned())
    }

    fn of(file: &[u8]) -> Option<Symbols> {
        let grain = place(file, 32)?;
        if !grain.is_power_of_two() || !(512..=65536).contains(&grain) {
            return None;
        }
        let stream = |wanted| stream(file, grain, wanted)?.bytes(file, grain);
        let id = array(&stream(ABOUT)?, 12)?;
        let types = stream(TYPES)?;
        let (header, first, len) = (place(&types, 4)?, u32_at(&types, 8)?, place(&types, 16)?);
        part(&types, header, len)?;
        let (mut at, end, mut records) = (header, header + len, Vec::new());
        while at < end {
            let len = usize::from(u16_at(&types, at)?);
            if len < 2 || at + 2 + len > end {
                return None;
            }
            records.push(at);
            at += 2 + len;
        }
        Some(Symbols {
            id,
            types,
            records,
            first,
        })
    }

    /// The kind and the bytes of type `number`.
    fn record(&self, number: u32) -> Option<(u16, &[u8])> {
        let at = *(self.records).get(number.checked_sub(self.first)? as usize)?;
        let len = usize::from(u16_at(&self.types, at)?);
        let record = part(&self.types, at + 2, len)?;
        Some((u16_at(record, 0)?, &record[2..]))
    }

    /// The list of the fields of the structure `name`, and how long it is.
    fn structure(&self, name: &str) -> Option<(u32, u64)> {
        let numbers = self.first..self.first.saturating_add(self.records.len() as u32);
        // Some are there twice: as drivers know them, cut short, and as the kernel itself does.
        let found = numbers.filter_map(|number| {
            let (kind, record) = self.record(number)?;
            if !matches!(kind, CLASS | STRUCTURE) || u16_at(record, 2)? & ONLY_NAMED != 0 {
                return None;
            }
            let (len, used) = number_at(record, 16)?;
            (text(record, 16 + used)? == name).then_some((u32_at(record, 4)?, len))
        });
        found.max_by_key(|(_, len)| *len)
    }

    /// How the structure `name` is laid out.
    pub fn layout(&self, name: &str) -> Result<Layout> {
        let found = self.structure(name);
        let (list, len) = found.ok_or_else(|| format!("this kernel has no structure {name}"))?;
        let mut fields = BTreeMap::new();
        self.fields(list, &mut fields)
            .ok_or_else(|| format!("the fields of {name} are of a kind that is unknown here"))?;
        let len = usize::try_from(len).map_err(|_| format!("{name} is too long"))?;
        Ok(Layout {
            name: name.to_owned(),
            len,
            fields,
        })
    }

    /// The numbers that the kernel has names for in the enumeration `name`.
    pub fn numbers(&self, name: &str) -> Result<Layout> {
        let mut numbers = self.first..self.first.saturating_add(self.records.len() as u32);
        let list = numbers.find_map(|number| {
            let (kind, record) = self.record(number)?;
            if kind != NUMBERS || u16_at(record, 2)? & ONLY_NAMED != 0 {
                return None;
            }
            (text(record, 12)? == name).then_some(u32_at(record, 8)?)
        });
        let list = list.ok_or_else(|| format!("this kernel has no numbers named {name}"))?;
        let mut fields = BTreeMap::new();
        self.fields(list, &mut fields)
            .ok_or_else(|| format!("the numbers of {name} are of a kind that is unknown here"))?;
        Ok(Layout {
            name: name.to_owned(),
            len: 4,
            fields,
        })
    }

    /// The addresses in the structure `name` and in those that are inside it, each by its name and its
    /// place, in the order of the places. What is one of several things (a union) is not looked into.
    pub fn addresses(&self, name: &str) -> Vec<(String, usize)> {
        let mut found = Vec::new();
        self.addresses_in(name, "", 0, 4, &mut found);
        found.sort_by_key(|(_, at)| *at);
        found
    }

    fn addresses_in(
        &self,
        name: &str,
        before: &str,
        from: usize,
        depth: usize,
        found: &mut Vec<(String, usize)>,
    ) -> Option<()> {
        const ADDRESS: u16 = 0x1002;
        // Of the types without a record, how they are held: as themselves, or by an address of 64 bits.
        const HELD: u32 = 0x700;
        const BY_ADDRESS: u32 = 0x600;
        let (list, _) = self.structure(name)?;
        let mut inside = Vec::new();
        self.each_field(list, &mut |field, kind, at| {
            let whole = format!("{before}{field}");
            match self.record(kind) {
                None if kind & HELD == BY_ADDRESS => found.push((whole, from + at)),
                Some((ADDRESS, _)) => found.push((whole, from + at)),
                Some((CLASS | STRUCTURE, record)) => {
                    let own = number_at(record, 16).and_then(|(_, used)| text(record, 16 + used));
                    inside.extend(own.map(|own| (own.to_owned(), whole, from + at)));
                }
                _ => {}
            }
        })?;
        for (own, whole, at) in inside.into_iter().filter(|_| depth > 0) {
            self.addresses_in(&own, &format!("{whole}."), at, depth - 1, found);
        }
        Some(())
    }

    fn fields(&self, list: u32, into: &mut BTreeMap<String, usize>) -> Option<()> {
        self.each_field(list, &mut |name, _, at| {
            into.insert(name.to_owned(), at);
        })
    }

    /// Tells `each` of every field of `list`: its name, the number of its type, and its place. Of a list of
    /// numbers it is the number, and no type.
    fn each_field(&self, list: u32, each: &mut dyn FnMut(&str, u32, usize)) -> Option<()> {
        let mut next = Some(list);
        // A long list goes on in another one, and never more often than there are types.
        for _ in 0..self.records.len() {
            let Some(list) = next.take() else {
                break;
            };
            let (kind, record) = self.record(list)?;
            if kind != FIELDS {
                return None;
            }
            let mut at = 0;
            while at < record.len() {
                // What fills up to a multiple of four says how much it is.
                if record[at] >= 0xF0 {
                    at += usize::from(record[at] & 0xF).max(1);
                    continue;
                }
                match u16_at(record, at)? {
                    MEMBER => {
                        let (place, used) = number_at(record, at + 8)?;
                        let name = text(record, at + 8 + used)?;
                        each(name, u32_at(record, at + 4)?, usize::try_from(place).ok()?);
                        at += 8 + used + name.len() + 1;
                    }
                    NUMBERED => {
                        let (number, used) = number_at(record, at + 4)?;
                        let name = text(record, at + 4 + used)?;
                        each(name, 0, usize::try_from(number).ok()?);
                        at += 4 + used + name.len() + 1;
                    }
                    BASE => at += 8 + number_at(record, at + 8)?.1,
                    MORE_FIELDS => {
                        next = Some(u32_at(record, at + 4)?);
                        at += 8;
                    }
                    STATIC_MEMBER | NESTED => at += 8 + text(record, at + 8)?.len() + 1,
                    _ => return None,
                }
            }
        }
        Some(())
    }
}

/// A place in the kernel by the name before it: the name, and how far behind it is. `sections` are where
/// the image's sections begin, in their order.
pub fn name_of(file: &[u8], sections: &[u32], at: u32) -> Option<(String, u32)> {
    let mut best: Option<(u32, String)> = None;
    each_name(file, sections, |place, name| {
        let is_nearer = best.as_ref().is_none_or(|(before, _)| *before <= place);
        if place <= at && is_nearer {
            best = Some((place, name.to_owned()));
        }
    })?;
    let (place, name) = best?;
    Some((name, at - place))
}

/// The place that is called `wanted`, as [`name_of`] has places.
pub fn place_of(file: &[u8], sections: &[u32], wanted: &str) -> Option<u32> {
    let mut found = None;
    each_name(file, sections, |place, name| {
        if name == wanted {
            found = Some(place);
        }
    })?;
    found
}

/// Every place with a public name, as [`name_of`] has places. None of a file that is not whole.
pub fn names(file: &[u8], sections: &[u32]) -> Vec<(u32, String)> {
    let mut all = Vec::new();
    let _ = each_name(file, sections, |place, name| {
        all.push((place, name.to_owned()))
    });
    all
}

/// Tells `each` of every place with a public name. `None` for a file that is not whole.
fn each_name(file: &[u8], sections: &[u32], mut each: impl FnMut(u32, &str)) -> Option<()> {
    const PLACES: usize = 3;
    const NAMED: u16 = 0x110E;
    let grain = place(file, 32)?;
    let stream = |wanted| stream(file, grain, wanted)?.bytes(file, grain);
    let names = stream(u16_at(&stream(PLACES)?, 20)?.into())?;
    let mut from = 0;
    while let Some(len) = u16_at(&names, from).filter(|len| *len >= 2) {
        let one = part(&names, from + 2, len.into())?;
        from += 2 + usize::from(len);
        if u16_at(one, 0)? != NAMED {
            continue;
        }
        let section = usize::from(u16_at(one, 10)?).checked_sub(1);
        let Some(section) = section.and_then(|section| sections.get(section)) else {
            continue;
        };
        each(section.checked_add(u32_at(one, 6)?)?, text(one, 12)?);
    }
    Some(())
}

impl Stream {
    fn bytes(&self, file: &[u8], grain: usize) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        for index in 0..self.len.div_ceil(grain) {
            let at = place(&self.blocks, index * 4)?.checked_mul(grain)?;
            bytes.extend_from_slice(part(file, at, grain.min(self.len - bytes.len()))?);
        }
        Some(bytes)
    }
}

/// The stream `wanted`. The list of all of them is in blocks as well, and so is the list of those blocks.
fn stream(file: &[u8], grain: usize, wanted: usize) -> Option<Stream> {
    let len = place(file, 44)?;
    let map = place(file, 52)?.checked_mul(grain)?;
    let blocks = part(file, map, len.div_ceil(grain).checked_mul(4)?)?.to_vec();
    let list = Stream { blocks, len }.bytes(file, grain)?;
    let count = place(&list, 0)?;
    let mut at = 4usize.checked_add(count.checked_mul(4)?)?;
    for index in 0..count {
        // A stream that was taken away has this length.
        let len = u32_at(&list, 4 + index * 4)?;
        let len = if len == u32::MAX { 0 } else { len as usize };
        let blocks = len.div_ceil(grain) * 4;
        if index == wanted {
            let blocks = part(&list, at, blocks)?.to_vec();
            return Some(Stream { blocks, len });
        }
        at = at.checked_add(blocks)?;
    }
    None
}

/// The number at `at`, which is as long as it needs to be, and how many bytes that is.
fn number_at(bytes: &[u8], at: usize) -> Option<(u64, usize)> {
    let first = u16_at(bytes, at)?;
    Some(match first {
        0..0x8000 => (first.into(), 2),
        0x8002 => (u16_at(bytes, at + 2)?.into(), 4),
        0x8004 => (u32_at(bytes, at + 2)?.into(), 6),
        0x800A => (u64_at(bytes, at + 2)?, 10),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::symbols::{enumeration, fields, file, member, more, structure, ID};

    #[test]
    fn w_fr1_a_structure_is_laid_out_as_this_builds_own_symbols_say() {
        // Enough to need a second block.
        let many: Vec<_> = (0..30)
            .map(|index| member(index * 8, &format!("Filler{index}")))
            .collect();
        let file = file(&[
            fields(&[member(70_000, "Last")]),
            fields(&[member(8, "Second"), more(0x1000)]),
            structure(ONLY_NAMED, 0, 0, "_BLOCK"),
            structure(0, 0x1000, 32, "_BLOCK"),
            structure(0, 0x1001, 64, "_BLOCK"),
            fields(&many),
            structure(0, 0x1005, 240, "_OTHER"),
            fields(&[enumeration(3, "Third"), enumeration(0x9000, "Far")]),
            crate::testing::symbols::numbers(0x1007, "_KINDS"),
        ]);
        let symbols = Symbols::read(&file).unwrap();
        assert_eq!(symbols.id, ID);
        let block = symbols.layout("_BLOCK").unwrap();
        assert_eq!((block.len, block.field("Second")), (64, Ok(8)));
        assert_eq!(block.field("Last"), Ok(70_000));
        assert!(block.field("Third").unwrap_err().contains("_BLOCK"));
        assert_eq!(symbols.layout("_OTHER").unwrap().field("Filler29"), Ok(232));
        assert!(symbols.layout("_NONE").is_err());
        let kinds = symbols.numbers("_KINDS").unwrap();
        assert_eq!(
            (kinds.field("Third"), kinds.field("Far")),
            (Ok(3), Ok(0x9000))
        );
        assert!(symbols.numbers("_OTHER").is_err());
    }

    #[test]
    fn w_fr1_the_addresses_in_a_structure_are_told_with_those_inside_it() {
        use crate::testing::symbols::member_of;
        const NUMBER: u32 = 0x23;
        let file = file(&[
            fields(&[member_of(NUMBER, 0, "Len"), member(8, "At")]),
            structure(ONLY_NAMED, 0, 0, "_INNER"),
            structure(0, 0x1000, 16, "_INNER"),
            fields(&[member(0, "First"), member_of(0x1001, 16, "Inner")]),
            structure(0, 0x1003, 32, "_OUTER"),
        ]);
        let found = Symbols::read(&file).unwrap().addresses("_OUTER");
        assert_eq!(found, [("First".into(), 0), ("Inner.At".into(), 24)]);
    }

    #[test]
    fn x_nfr7_symbols_that_are_cut_off_or_wrong_are_an_error() {
        let whole = file(&[fields(&[member(0, "A")]), structure(0, 0x1000, 8, "_A")]);
        assert!(Symbols::read(&whole).unwrap().layout("_A").is_ok());
        for len in (0..whole.len()).step_by(4) {
            let _ = Symbols::read(&whole[..len]).map(|symbols| symbols.layout("_A"));
        }
        for at in (32..whole.len()).step_by(4) {
            let mut wrong = whole.clone();
            wrong[at..at + 4].fill(0xFF);
            let _ = Symbols::read(&wrong).map(|symbols| symbols.layout("_A"));
        }
    }
}
