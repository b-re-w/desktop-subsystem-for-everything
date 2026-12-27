//! Settings that a system did not write to their end: what is missing is in their two logs.
//!
//! A system writes what changed into a log first, and into the file itself only later or when it ends. So whoever starts it
//! after it ended without a word puts the two together, as every loader does. The form of the file and its logs is the one
//! that `regf` was found to have by those who look into it for evidence, and the logs of the maker's own image have it.

use crate::bytes::{part, u32_at, u64_at};
use crate::hive::CELLS;
use crate::settings::{put, seal};
use crate::Result;

/// Where the first part of a log begins, and what the length of each is a multiple of.
const SECTOR: usize = 512;
/// What a part has before the list of its pages.
const HEAD: usize = 40;

/// The sum that each part of a log has of itself (Marvin32, with the number that is the same for all).
fn sum(bytes: &[u8]) -> u64 {
    fn mix([mut low, mut high]: [u32; 2]) -> [u32; 2] {
        high ^= low;
        low = low.rotate_left(20).wrapping_add(high);
        high = high.rotate_left(9) ^ low;
        low = low.rotate_left(27).wrapping_add(high);
        [low, high.rotate_left(19)]
    }
    let mut state = [0x7A4E_55C5u32, 0x82EF_4D88];
    let mut words = bytes.chunks_exact(4);
    for word in words.by_ref() {
        let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        state = mix([state[0].wrapping_add(word), state[1]]);
    }
    let mut last = [0; 4];
    let rest = words.remainder();
    last[..rest.len()].copy_from_slice(rest);
    last[rest.len()] = 0x80;
    let [low, high] = state;
    let [low, high] = mix(mix([low.wrapping_add(u32::from_le_bytes(last)), high]));
    u64::from(high) << 32 | u64::from(low)
}

/// Whether the first page of a file of settings, or of a log, is as it was written.
fn is_whole(file: &[u8]) -> bool {
    let mut head = match part(file, 0, SECTOR) {
        Some(head) if head.starts_with(b"regf") => head.to_vec(),
        _ => return false,
    };
    let said = u32_at(&head, 508);
    seal(&mut head);
    u32_at(&head, 508) == said
}

/// What was changed at one time.
struct Change<'a> {
    number: u32,
    /// How long everything behind the first page was then.
    len: usize,
    /// The stretches behind the first page, each with where it is.
    pages: Vec<(usize, &'a [u8])>,
}

/// The change at `at` in `log`, and where the next one is. `None` behind the last one that was written to its end.
fn change(log: &[u8], at: usize) -> Option<(Change<'_>, usize)> {
    let len = u32_at(log, at.checked_add(4)?)? as usize;
    if len < HEAD || len % SECTOR != 0 {
        return None;
    }
    let bytes = part(log, at, len).filter(|bytes| bytes.starts_with(b"HvLE"))?;
    if u64_at(bytes, 24)? != sum(&bytes[HEAD..]) || u64_at(bytes, 32)? != sum(&bytes[..32]) {
        return None;
    }
    let count = u32_at(bytes, 20)? as usize;
    let mut from = count.checked_mul(8)?.checked_add(HEAD)?;
    let mut pages = Vec::new();
    for index in 0..count.min(len / 8) {
        let [place, len] = [0, 4].map(|more| u32_at(bytes, HEAD + index * 8 + more));
        let (place, len) = (place? as usize, len? as usize);
        pages.push((place, part(bytes, from, len)?));
        from += len;
    }
    let change = Change {
        number: u32_at(bytes, 12)?,
        len: u32_at(bytes, 16)? as usize,
        pages,
    };
    Some((change, at + len))
}

/// The settings `file` with what only their `logs` have. `None` when they were written to their end.
pub fn whole(file: &[u8], logs: [&[u8]; 2]) -> Result<Option<Vec<u8>>> {
    /// The longest that settings can be.
    const LONGEST: usize = 1 << 31;
    if !is_whole(file) {
        // The first page is written alone, so this is no file of settings, or it was not the system that wrote to it.
        return Err("the first page of the settings is not what was written there".to_owned());
    }
    let [began, done] = [4, 8].map(|at| u32_at(file, at).unwrap_or(0));
    if began == done {
        return Ok(None);
    }
    let mut changes = Vec::new();
    for log in logs.into_iter().filter(|log| is_whole(log)) {
        let mut at = SECTOR;
        while let Some((change, next)) = change(log, at) {
            changes.push(change);
            at = next;
        }
    }
    changes.sort_by_key(|change| change.number);
    let mut file = file.to_vec();
    let mut next = done;
    for change in changes {
        // One that the file has already, and one behind a gap, which belongs to nothing that is known.
        if change.number != next {
            continue;
        }
        if change.len > LONGEST || change.len % CELLS != 0 {
            return Err("a log of the settings says of them what cannot be".to_owned());
        }
        file.resize(CELLS + change.len, 0);
        for (at, page) in change.pages {
            let into = file
                .get_mut(CELLS + at..)
                .and_then(|it| it.get_mut(..page.len()));
            into.ok_or("a log of the settings has more than they are long")?
                .copy_from_slice(page);
        }
        put(&mut file, 40, change.len as u32);
        next = next.wrapping_add(1);
    }
    // Without any change the file is as it was before the one that did not come to be.
    for at in [4, 8] {
        put(&mut file, at, next);
    }
    seal(&mut file[..CELLS]);
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::Hive;
    use crate::settings::Settings;

    fn settings(number: u32) -> Vec<u8> {
        let mut all = Settings::default();
        all.key("Select").number("Current", number);
        all.file("SYSTEM")
    }

    /// A part of a log, by which the page at `at` becomes `page`.
    fn part(number: u32, len: usize, at: usize, page: &[u8]) -> Vec<u8> {
        let whole = (HEAD + 8 + page.len()).next_multiple_of(SECTOR);
        let mut bytes = b"HvLE".to_vec();
        for word in [whole as u32, 0, number, len as u32, 1] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0; 16]);
        for word in [at, page.len()] {
            bytes.extend((word as u32).to_le_bytes());
        }
        bytes.extend(page);
        bytes.resize(whole, 0);
        let own = sum(&bytes[HEAD..]);
        bytes[24..32].copy_from_slice(&own.to_le_bytes());
        let own = sum(&bytes[..32]);
        bytes[32..40].copy_from_slice(&own.to_le_bytes());
        bytes
    }

    fn numbered(mut file: Vec<u8>, began: u32, done: u32) -> Vec<u8> {
        put(&mut file, 4, began);
        put(&mut file, 8, done);
        seal(&mut file[..CELLS]);
        file
    }

    fn current(file: &[u8]) -> Option<u32> {
        Hive::read(file).unwrap().key("Select")?.number("Current")
    }

    #[test]
    fn w_fr8_settings_that_were_not_written_to_their_end_are_made_whole_by_their_logs() {
        let [old, new, newest] = [1, 2, 3].map(settings);
        assert_eq!(whole(&old, [&[], &[]]), Ok(None));
        let len = old.len() - CELLS;
        let file = numbered(old.clone(), 8, 7);
        assert!(Hive::read(&file).is_err());
        let log = |parts: &[Vec<u8>]| [&old[..SECTOR], &parts.concat()].concat();
        let [new, newest] = [new, newest].map(|file| file[CELLS..].to_vec());
        let first = log(&[part(6, len, 0, &newest), part(7, len, 0, &new)]);
        let second = log(&[part(8, len, 0, &newest)]);
        let read = |logs| whole(&file, logs).unwrap().unwrap();
        assert_eq!(current(&read([&first, &[]])), Some(2));
        // The two are one behind the other, whichever is which.
        assert_eq!(current(&read([&second, &first])), Some(3));
        // Without the one between them the later one is not taken, and what is cut off is not either.
        assert_eq!(current(&read([&second, &[]])), Some(1));
        for cut in (SECTOR..first.len() - 1).step_by(SECTOR) {
            assert_eq!(current(&read([&first[..cut], &[]])), Some(1));
        }
        let mut other = first.clone();
        other[SECTOR + part(6, len, 0, &newest).len() + 100] ^= 1;
        assert_eq!(current(&read([&other, &[]])), Some(1));
        let mut odd = file.clone();
        odd[8] ^= 1;
        assert!(whole(&odd, [&first, &[]]).is_err());
    }
}
