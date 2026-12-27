//! Who may do what with a file, as Windows keeps it: what a new folder gets of the one that it is in.

use dsw_nt::bytes::{part, place, u16_at, u32_at};

/// What a rule is for: files in the folder, folders in it, those right in it alone, and not the folder itself.
const FILES: u8 = 1;
const FOLDERS: u8 = 2;
const NO_FURTHER: u8 = 4;
const NOT_ITSELF: u8 = 8;
/// It came from the folder above.
const FROM_ABOVE: u8 = 16;

/// The rules are there, whoever changes those above does not change these, and they came from above.
const HAS_RULES: u16 = 4;
const PROTECTED: u16 = 0x1000;
const CAME: u16 = 0x400;
const IN_ONE: u16 = 0x8000;

/// The system itself, and whoever made the file, which is put in the place of the second one.
const SYSTEM: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
const MAKER: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    kind: u8,
    flags: u8,
    may: u32,
    /// Whom it is for, and what else it says.
    rest: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rights {
    owner: Vec<u8>,
    group: Vec<u8>,
    rules: Vec<Rule>,
    is_protected: bool,
}

/// Whether `who` begins with one whose number is of some computer or domain.
fn is_account(who: &[u8]) -> bool {
    const OF_A_COMPUTER: [u8; 10] = [0, 0, 0, 0, 0, 5, 21, 0, 0, 0];
    who.len() >= 12 && who[0] == 1 && who[2..12] == OF_A_COMPUTER
}

/// What may be done with a file or a key of the settings, for what may be done with anything: all, to run it, to write and
/// to read. Windows writes it so once a file has it.
const OF_FILES: [(u32, u32); 4] = [
    (28, 0x1F_01FF),
    (29, 0x12_00A0),
    (30, 0x12_0116),
    (31, 0x12_0089),
];
const OF_KEYS: [(u32, u32); 4] = [
    (28, 0x0F_003F),
    (29, 0x02_0019),
    (30, 0x02_0006),
    (31, 0x02_0019),
];

fn of_kind(may: u32, all: [(u32, u32); 4]) -> u32 {
    let more = all.iter().filter(|(bit, _)| may >> bit & 1 != 0);
    more.fold(may & 0x0FFF_FFFF, |may, (_, more)| may | more)
}

impl Rights {
    /// Those of a file that `bytes` have, in one piece. `None` for what is cut off.
    pub fn read(bytes: &[u8]) -> Option<Rights> {
        Self::of(bytes, OF_FILES)
    }

    /// Those of a key of the settings.
    pub fn of_key(bytes: &[u8]) -> Option<Rights> {
        Self::of(bytes, OF_KEYS)
    }

    /// What a key gets that `said` is said of, below one with these. What is above goes on there, behind what is said, but
    /// where that is protected. With no rules in it, it says nothing.
    pub fn below_key(&self, said: Option<&[u8]>) -> Option<Rights> {
        let how = said.map_or(Some(0), |said| u16_at(said, 2))?;
        let own = match said.filter(|_| how & HAS_RULES != 0) {
            Some(said) => Some(Self::of_key(said)?),
            None => None,
        };
        Some(self.below(own, true))
    }

    fn of(bytes: &[u8], kind: [(u32, u32); 4]) -> Option<Rights> {
        let who = |at: usize| -> Option<Vec<u8>> {
            match place(bytes, at)? {
                0 => Some(SYSTEM.to_vec()),
                at => {
                    let count = usize::from(*bytes.get(at.checked_add(1)?)?);
                    part(bytes, at, 8 + count * 4).map(<[u8]>::to_vec)
                }
            }
        };
        let mut rules = Vec::new();
        let list = place(bytes, 16)?;
        if list != 0 {
            let mut at = list.checked_add(8)?;
            for _ in 0..u16_at(bytes, list + 4)? {
                let len = usize::from(u16_at(bytes, at + 2)?);
                let rule = part(bytes, at, len).filter(|rule| rule.len() >= 8)?;
                rules.push(Rule {
                    kind: rule[0],
                    flags: rule[1],
                    may: of_kind(u32_at(rule, 4)?, kind),
                    rest: rule[8..].to_vec(),
                });
                at += len;
            }
        }
        Some(Rights {
            owner: who(4)?,
            group: who(8)?,
            rules,
            is_protected: u16_at(bytes, 2)? & PROTECTED != 0,
        })
    }

    /// These without anybody whom only one computer knows: its users, and accounts and groups that somebody made there.
    pub fn without_accounts(mut self) -> Rights {
        for who in [&mut self.owner, &mut self.group] {
            if is_account(who) {
                *who = SYSTEM.to_vec();
            }
        }
        self.rules.retain(|rule| !is_account(&rule.rest));
        self
    }

    /// What a new file or folder in one with these gets, beside `own` ones that it is made with.
    pub fn below(&self, own: Option<Rights>, is_folder: bool) -> Rights {
        let mut own = own.unwrap_or_else(|| Rights {
            owner: SYSTEM.to_vec(),
            group: SYSTEM.to_vec(),
            rules: Vec::new(),
            is_protected: false,
        });
        if own.is_protected {
            return own;
        }
        for rule in &self.rules {
            let is_for = |what: u8| rule.flags & what != 0;
            let goes_on = is_folder && !is_for(NO_FURTHER);
            let is_for_it = if is_folder {
                is_for(FOLDERS)
            } else {
                is_for(FILES)
            };
            let kept = if goes_on {
                rule.flags & (FILES | FOLDERS)
            } else {
                0
            };
            let is_makers = rule.rest == MAKER;
            if is_for_it {
                let rest = if is_makers {
                    own.owner.clone()
                } else {
                    rule.rest.clone()
                };
                // For whoever makes something further below it is said once more.
                let flags = if is_makers {
                    FROM_ABOVE
                } else {
                    FROM_ABOVE | kept
                };
                own.rules.push(Rule {
                    flags,
                    rest,
                    ..*rule
                });
            }
            if goes_on && (is_makers || !is_for_it) && kept != 0 {
                let flags = FROM_ABOVE | NOT_ITSELF | kept;
                let rest = rule.rest.clone();
                own.rules.push(Rule {
                    flags,
                    rest,
                    ..*rule
                });
            }
        }
        own
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut list = Vec::new();
        for rule in &self.rules {
            list.extend([rule.kind, rule.flags]);
            list.extend((8 + rule.rest.len() as u16).to_le_bytes());
            list.extend(rule.may.to_le_bytes());
            list.extend(&rule.rest);
        }
        let how = IN_ONE | HAS_RULES | if self.is_protected { PROTECTED } else { CAME };
        let list_at = 20;
        let owner_at = list_at + 8 + list.len();
        let group_at = owner_at + self.owner.len();
        let mut bytes = vec![1, 0];
        bytes.extend(how.to_le_bytes());
        for at in [owner_at, group_at, 0, list_at] {
            bytes.extend((at as u32).to_le_bytes());
        }
        bytes.extend([2, 0]);
        bytes.extend((8 + list.len() as u16).to_le_bytes());
        bytes.extend((self.rules.len() as u32).to_le_bytes());
        bytes.extend(list);
        bytes.extend(&self.owner);
        bytes.extend(&self.group);
        bytes
    }
}

/// What the services' manager makes of `rights` before it writes them down for a service: what may be done with anything is
/// what may be done with a service, and what is nothing for a service is not there. A rule that is only for what is below
/// stays as it is.
pub fn of_a_service(mut rights: Vec<u8>) -> Vec<u8> {
    const OF_SERVICES: [(u32, u32); 4] = [
        (28, 0x0F_01FF),
        (29, 0x02_0170),
        (30, 0x02_0002),
        (31, 0x02_008D),
    ];
    /// All that there is for a service.
    const ALL: u32 = 0x0F_01FF;
    let list = place(&rights, 16).filter(|list| *list != 0);
    let count = list.and_then(|list| u16_at(&rights, list + 4)).unwrap_or(0);
    let mut at = list.unwrap_or(0) + 8;
    for _ in 0..count {
        let head = (u16_at(&rights, at + 2), u32_at(&rights, at + 4));
        let (Some(len), Some(may)) = head else {
            break;
        };
        if rights[at + 1] & NOT_ITSELF == 0 {
            let may = of_kind(may, OF_SERVICES) & ALL;
            rights[at + 4..at + 8].copy_from_slice(&may.to_le_bytes());
        }
        at += usize::from(len);
    }
    rights
}

/// The rights that `text` says (SDDL), in one piece. Only Windows knows how.
#[cfg(windows)]
pub fn of_text(text: &str) -> std::io::Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };

    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut found = std::ptr::null_mut();
    let mut len = 0;
    // SAFETY: the text ends with a zero, and there is room for the two answers.
    let done = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &mut found,
            &mut len,
        )
    };
    if done == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: it says how long what it made is, which is there until it is given back, once.
    unsafe {
        let bytes = std::slice::from_raw_parts(found.cast::<u8>(), len as usize).to_vec();
        LocalFree(found);
        Ok(bytes)
    }
}

#[cfg(not(windows))]
pub fn of_text(_: &str) -> std::io::Result<Vec<u8>> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERYBODY: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    const ALL: u32 = 0x1F_01FF;

    fn rule(flags: u8, may: u32, whom: &[u8]) -> Rule {
        Rule {
            kind: 0,
            flags,
            may,
            rest: whom.to_vec(),
        }
    }

    fn rights(rules: Vec<Rule>, is_protected: bool) -> Rights {
        Rights {
            owner: EVERYBODY.to_vec(),
            group: SYSTEM.to_vec(),
            rules,
            is_protected,
        }
    }

    #[test]
    fn w_fr8_a_new_folder_has_what_the_one_above_gives_to_those_in_it() {
        let above = rights(
            vec![
                rule(0, ALL, SYSTEM),
                rule(FILES | FOLDERS, 1, SYSTEM),
                rule(FILES, 2, EVERYBODY),
                rule(FOLDERS | NO_FURTHER, 4, EVERYBODY),
                rule(FILES | FOLDERS | NOT_ITSELF, 8, MAKER),
            ],
            true,
        );
        assert_eq!(Rights::read(&above.bytes()), Some(above.clone()));
        let folder = above.below(None, true).rules;
        let came = |flags: u8| flags | FROM_ABOVE;
        let expected = [
            rule(came(FILES | FOLDERS), 1, SYSTEM),
            rule(came(FILES | NOT_ITSELF), 2, EVERYBODY),
            rule(came(0), 4, EVERYBODY),
            rule(came(0), 8, SYSTEM),
            rule(came(FILES | FOLDERS | NOT_ITSELF), 8, MAKER),
        ];
        assert_eq!(folder, expected);
        let file = above.below(None, false).rules;
        let expected = [
            rule(came(0), 1, SYSTEM),
            rule(came(0), 2, EVERYBODY),
            rule(came(0), 8, SYSTEM),
        ];
        assert_eq!(file, expected);
        // Its own come first, and one that is protected has no others.
        let own = rights(vec![rule(0, ALL, EVERYBODY)], false);
        assert_eq!(above.below(Some(own.clone()), false).rules.len(), 4);
        let own = Rights {
            is_protected: true,
            ..own
        };
        assert_eq!(above.below(Some(own.clone()), true), own);
    }

    #[test]
    fn w_fr1_a_key_has_what_the_one_above_gives_but_where_what_is_said_of_it_is_protected() {
        const IN_THEM: u8 = FOLDERS;
        let above = rights(vec![rule(IN_THEM, 1, EVERYBODY)], true);
        let came = rule(IN_THEM | FROM_ABOVE, 1, EVERYBODY);
        let none = above.below_key(None).unwrap();
        assert_eq!(none.rules, std::slice::from_ref(&came));
        let own = rights(vec![rule(IN_THEM, 1 << 31, SYSTEM)], false);
        let read = rule(IN_THEM, 0x2_0019, SYSTEM);
        let with_above = above.below_key(Some(&own.bytes())).unwrap();
        assert_eq!(with_above.rules, [read.clone(), came]);
        // So it is as well where nothing says that some came from above: a part writes `D:(A;...)` for both.
        let mut alone = own.bytes();
        alone[2..4].copy_from_slice(&(IN_ONE | HAS_RULES).to_le_bytes());
        assert_eq!(above.below_key(Some(&alone)), Some(with_above));
        alone[2..4].copy_from_slice(&(IN_ONE | HAS_RULES | PROTECTED).to_le_bytes());
        assert_eq!(above.below_key(Some(&alone)).unwrap().rules, [read]);
        // Only what is to be written down is said there.
        alone[2..4].copy_from_slice(&IN_ONE.to_le_bytes());
        assert_eq!(above.below_key(Some(&alone)), Some(none));
    }

    #[test]
    fn w_fr1_a_service_has_the_rights_that_are_said_for_anything_as_its_own() {
        let said = |rules| rights(rules, true).bytes();
        let all = |may| rule(0, may, SYSTEM);
        let below = rule(FOLDERS | NOT_ITSELF, 1 << 28, SYSTEM);
        let given = said(vec![
            all(1 << 31),
            all(5 << 29),
            all(0x11F_FFFF),
            below.clone(),
        ]);
        let expected = said(vec![all(0x2_008D), all(0x2_01FD), all(0xF_01FF), below]);
        assert_eq!(of_a_service(given), expected);
        // Rights without a list, and what is cut off.
        assert_eq!(of_a_service(vec![0; 20]), [0; 20]);
        assert_eq!(of_a_service(Vec::new()), []);
    }

    #[test]
    fn w_fr8_nobody_whom_this_computer_alone_knows_is_in_the_rights() {
        let mut user = vec![1, 5, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0];
        user.extend([7; 16]);
        let mut all = rights(vec![rule(0, 1, &user), rule(0, 2, EVERYBODY)], true);
        all.owner = user;
        let left = Rights::read(&all.bytes()).unwrap().without_accounts();
        assert_eq!(
            (left.owner, left.rules),
            (SYSTEM.to_vec(), vec![rule(0, 2, EVERYBODY)])
        );
    }

    #[test]
    fn w_fr8_rights_are_those_of_files_and_what_is_cut_off_is_none() {
        let all = rights(
            vec![rule(0, 1 << 28, SYSTEM), rule(0, 3 << 30, SYSTEM)],
            false,
        );
        let bytes = all.bytes();
        let read = Rights::read(&bytes).unwrap();
        assert_eq!((read.rules[0].may, read.rules[1].may), (ALL, 0x12_019F));
        for len in 0..bytes.len() {
            assert_eq!(Rights::read(&bytes[..len]), None);
        }
    }
}
