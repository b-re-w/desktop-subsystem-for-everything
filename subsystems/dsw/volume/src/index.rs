//! The lists that NTFS finds things by: the names in a folder, and two of the rights of files. Each is in an order, and
//! in blocks that form a tree once it is long.
//!
//! An entry is in one block only, also those between two blocks of a lower level. The tree is made whole, with every
//! block full: only which entries begin and end each block is kept.

use crate::attribute::{rounded, seal};

/// How long a block is.
pub const BLOCK: usize = 4096;
/// Where the entries of a block are.
const ENTRIES: usize = 0x40;
/// Where that is counted from.
const HEAD: usize = 0x18;
/// The entry that ends every list, and what is behind an entry that leads to a lower block.
const END: usize = 16;
const LEADS: usize = 8;

const IS_LED: u16 = 1;
const IS_END: u16 = 2;

/// The entries of a list, in their order.
pub trait Entries {
    fn count(&self) -> usize;
    /// How long what [`Entries::put`] adds is.
    fn len(&self, index: usize) -> usize;
    /// Adds the entry, whose head says neither how long it is nor what flags it has.
    fn put(&self, index: usize, into: &mut Vec<u8>);
}

/// A block of a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    /// On the lowest level its first entry, and else the first block that it leads to.
    first: u32,
    /// How many entries it has itself, or how many blocks it leads to.
    count: u32,
    /// The entry behind all that are in it and below it.
    end: u32,
    is_lowest: bool,
}

/// How the entries are in blocks. Without a block all of them are in the record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blocks(Vec<Block>);

/// The parts of a list in the record: what is at its head, and whether there are blocks.
pub struct Root {
    /// The kind of attribute that the list is of, or 0.
    pub of: u32,
    /// The number of the order.
    pub order: u32,
}

/// Divides what is `lens` long, one behind the other, into parts of `room` with one between each two. The first of each
/// part and how many it has.
fn divided(lens: &[usize], room: usize) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let (mut first, mut used) = (0, 0);
    for (index, len) in lens.iter().enumerate() {
        if used + len > room {
            // This one is between two parts.
            parts.push((first, index - first));
            (first, used) = (index + 1, 0);
        } else {
            used += len;
        }
    }
    if first == lens.len() && !parts.is_empty() {
        // Nothing is left for the last part, so the one before gives its last entry to be between them.
        let last = parts.len() - 1;
        parts[last].1 -= 1;
        first -= 1;
    }
    parts.push((first, lens.len() - first));
    parts
}

impl Blocks {
    /// The blocks for `entries` where the record has `room` for them and their end.
    pub fn of(entries: &dyn Entries, room: usize) -> Blocks {
        let lens: Vec<usize> = (0..entries.count()).map(|one| entries.len(one)).collect();
        if lens.iter().sum::<usize>() + END <= room {
            return Blocks::default();
        }
        let mut blocks: Vec<Block> = divided(&lens, BLOCK - ENTRIES - END)
            .into_iter()
            .map(|(first, count)| Block {
                first: first as u32,
                count: count as u32,
                end: (first + count) as u32,
                is_lowest: true,
            })
            .collect();
        let mut level = 0..blocks.len();
        while level.len() > 1 {
            // Between each two is the entry behind the first of them.
            let between = &blocks[level.start..level.end - 1];
            let lens: Vec<usize> = between
                .iter()
                .map(|one| lens[one.end as usize] + LEADS)
                .collect();
            let above = divided(&lens, BLOCK - ENTRIES - END - LEADS);
            let next = blocks.len();
            for (first, count) in above {
                let first = level.start + first;
                blocks.push(Block {
                    first: first as u32,
                    count: count as u32 + 1,
                    end: blocks[first + count].end,
                    is_lowest: false,
                });
            }
            level = next..blocks.len();
        }
        Blocks(blocks)
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// How much memory they take.
    pub fn len(&self) -> usize {
        self.0.capacity() * size_of::<Block>()
    }

    /// The value of the attribute in the record that the list begins with.
    pub fn root(&self, entries: &dyn Entries, root: &Root) -> Vec<u8> {
        let mut value = Vec::new();
        value.extend(root.of.to_le_bytes());
        value.extend(root.order.to_le_bytes());
        value.extend((BLOCK as u32).to_le_bytes());
        value.extend(1u32.to_le_bytes());
        let mut list = Vec::new();
        match self.0.len().checked_sub(1) {
            // The last block is the one above all others.
            Some(top) => put_end(&mut list, Some(top as u64)),
            None => {
                (0..entries.count()).for_each(|index| put(&mut list, entries, index, None));
                put_end(&mut list, None);
            }
        }
        let len = END + list.len();
        value.extend(head(len, len, !self.0.is_empty()));
        value.extend(list);
        value
    }

    /// The block `number`.
    pub fn block(&self, entries: &dyn Entries, number: usize) -> Vec<u8> {
        let one = self.0[number];
        let mut list = Vec::new();
        if one.is_lowest {
            for index in one.first..one.first + one.count {
                put(&mut list, entries, index as usize, None);
            }
            put_end(&mut list, None);
        } else {
            let last = one.first + one.count - 1;
            for below in one.first..last {
                let between = self.0[below as usize].end as usize;
                put(&mut list, entries, between, Some(below.into()));
            }
            put_end(&mut list, Some(last.into()));
        }
        let mut block = Vec::with_capacity(BLOCK);
        block.extend(b"INDX");
        // Where the words that the ends of its sectors had are, and how many with the number.
        block.extend(0x28u16.to_le_bytes());
        block.extend(9u16.to_le_bytes());
        block.extend([0; 8]);
        block.extend((number as u64).to_le_bytes());
        block.extend(head(
            ENTRIES - HEAD + list.len(),
            BLOCK - HEAD,
            !one.is_lowest,
        ));
        block[HEAD..HEAD + 4].copy_from_slice(&((ENTRIES - HEAD) as u32).to_le_bytes());
        block.resize(ENTRIES, 0);
        block.extend(list);
        block.resize(BLOCK, 0);
        seal(&mut block, 0x28);
        block
    }
}

/// The head of a list that is `len` long with it, in a room for it that is `room` long. The entries are right behind.
fn head(len: usize, room: usize, leads: bool) -> Vec<u8> {
    let words = [END as u32, len as u32, room as u32, leads.into()];
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}

/// Adds the entry `index` with its length and flags, and the block of what is before it.
fn put(list: &mut Vec<u8>, entries: &dyn Entries, index: usize, leads: Option<u64>) {
    let from = list.len();
    entries.put(index, list);
    list.resize(from + rounded(list.len() - from), 0);
    lead(list, from, 0, leads);
}

fn put_end(list: &mut Vec<u8>, leads: Option<u64>) {
    let from = list.len();
    list.extend([0; END]);
    lead(list, from, IS_END, leads);
}

fn lead(list: &mut Vec<u8>, from: usize, flags: u16, leads: Option<u64>) {
    if let Some(block) = leads {
        list.extend(block.to_le_bytes());
    }
    let len = (list.len() - from) as u16;
    let flags = flags | leads.map_or(0, |_| IS_LED);
    list[from + 8..from + 10].copy_from_slice(&len.to_le_bytes());
    list[from + 12..from + 14].copy_from_slice(&flags.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr8_no_part_of_a_list_is_empty_and_nothing_of_it_is_lost() {
        for count in 1..60 {
            let lens: Vec<usize> = (0..count).map(|index| 8 + index * 7 % 5 * 8).collect();
            let parts = divided(&lens, 64);
            let mut next = 0;
            for (index, (first, count)) in parts.iter().enumerate() {
                assert_eq!(*first, next, "{lens:?}");
                assert!(*count > 0, "{lens:?}: {parts:?}");
                assert!(lens[*first..first + count].iter().sum::<usize>() <= 64);
                next = first + count + usize::from(index + 1 < parts.len());
            }
            assert_eq!(next, lens.len());
        }
    }
}
