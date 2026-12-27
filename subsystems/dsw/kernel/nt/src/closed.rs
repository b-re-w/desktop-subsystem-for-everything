//! Which keys of the settings somebody may not read, by the rights that the file has: a system that may not read its own
//! ends as it starts, and says no more than that it was refused something.

use crate::bytes::{part, place, u16_at, u32_at};
use crate::hive::{Hive, Key};
use crate::Result;

/// The system itself, its administrators, its users, whoever has said who he is, and everybody.
const SYSTEM: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
const ADMINISTRATORS: &[u8] = &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0];
const USERS: &[u8] = &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x21, 2, 0, 0];
const KNOWN: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 11, 0, 0, 0];
const EVERYBODY: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];

/// All that reading a key asks for.
const READ: u32 = 0x02_0019;

/// What `rights` let `who` do with a key. `None` for rights that are cut off.
fn may(rights: &[u8], who: &[&[u8]]) -> Option<u32> {
    const HAS_LIST: u16 = 4;
    const NOT_ITSELF: u8 = 8;
    // For what may be done with anything: all, to run it, to write and to read.
    const OF_ANYTHING: [(u32, u32); 4] = [(28, 0x0F_003F), (29, READ), (30, 0x02_0006), (31, READ)];
    let list = place(rights, 16)?;
    if u16_at(rights, 2)? & HAS_LIST == 0 || list == 0 {
        return Some(u32::MAX);
    }
    let (mut may, mut may_not) = (0, 0);
    let mut at = list + 8;
    for _ in 0..u16_at(rights, list + 4)? {
        let rule = part(rights, at, usize::from(u16_at(rights, at + 2)?))?;
        at += rule.len();
        let is_for_it = rule.get(1)? & NOT_ITSELF == 0;
        if !is_for_it || !who.contains(&rule.get(8..)?) {
            continue;
        }
        let of = u32_at(rule, 4)?;
        let more = OF_ANYTHING.iter().filter(|(bit, _)| of >> bit & 1 != 0);
        let of = more.fold(of, |of, (_, more)| of | more);
        // What was said first holds.
        match rule[0] {
            0 => may |= of & !may_not,
            1 => may_not |= of & !may,
            _ => {}
        }
    }
    Some(may)
}

fn to(file: &[u8], who: &[&[u8]]) -> Result<Vec<String>> {
    let first = Hive::read(file)?.key("").ok_or("it has no first key")?;
    let mut waiting: Vec<(String, Key<'_>)> = vec![(String::new(), first)];
    let mut closed = Vec::new();
    while let Some((path, key)) = waiting.pop() {
        let cut = || format!("the key {path} is cut off");
        let rights = key.rights().ok_or_else(cut)?;
        let may = may(rights, who).ok_or_else(cut)?;
        for below in key.keys().ok_or_else(cut)? {
            let name = below.name().to_lowercase();
            let path = match &*path {
                "" => name,
                path => format!(r"{path}\{name}"),
            };
            waiting.push((path, below));
        }
        if may & READ != READ {
            closed.push(path);
        }
    }
    closed.sort();
    Ok(closed)
}

/// The keys of the hive `file` that the system itself may not read, in small letters.
pub fn to_the_system(file: &[u8]) -> Result<Vec<String>> {
    to(file, &[SYSTEM, ADMINISTRATORS, KNOWN, EVERYBODY])
}

/// Those that its administrators may not read.
pub fn to_administrators(file: &[u8]) -> Result<Vec<String>> {
    to(file, &[ADMINISTRATORS, USERS, KNOWN, EVERYBODY])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    /// Rights with these rules: whether each lets, for what, and whom.
    fn rights(rules: &[(u8, u8, u32, &[u8])]) -> Vec<u8> {
        let mut list = Vec::new();
        for (kind, flags, may, whom) in rules {
            list.extend([*kind, *flags]);
            list.extend((8 + whom.len() as u16).to_le_bytes());
            list.extend(may.to_le_bytes());
            list.extend(*whom);
        }
        let owner = 28 + list.len() as u32;
        let mut bytes = vec![1, 0, 4, 0x80];
        for at in [owner, owner, 0, 20] {
            bytes.extend(at.to_le_bytes());
        }
        bytes.extend([2, 0]);
        bytes.extend((8 + list.len() as u16).to_le_bytes());
        bytes.extend((rules.len() as u32).to_le_bytes());
        bytes.extend(list);
        bytes.extend(SYSTEM);
        bytes
    }

    #[test]
    fn w_fr1_keys_that_the_system_may_not_read_are_told_before_it_starts() {
        const ALL: u32 = 1 << 28;
        let mut all = Settings::default();
        for (name, rules) in [
            ("open", vec![(0, 0, ALL, SYSTEM)]),
            ("everybodys", vec![(0, 0, READ, EVERYBODY)]),
            ("closed", vec![(0, 0, ALL, USERS)]),
            ("below", vec![(0, 8, ALL, SYSTEM)]),
            ("nobodys", vec![]),
            ("refused", vec![(1, 0, 1, EVERYBODY), (0, 0, ALL, SYSTEM)]),
            ("in part", vec![(0, 0, 1, SYSTEM)]),
        ] {
            all.key(&format!(r"A\{name}")).rights = Some(rights(&rules).into());
        }
        let file = all.file("TEST");
        let closed = [
            r"a\below",
            r"a\closed",
            r"a\in part",
            r"a\nobodys",
            r"a\refused",
        ];
        assert_eq!(to_the_system(&file).unwrap(), closed);
        let closed = [
            r"a\below",
            r"a\in part",
            r"a\nobodys",
            r"a\open",
            r"a\refused",
        ];
        assert_eq!(to_administrators(&file).unwrap(), closed);
    }
}
