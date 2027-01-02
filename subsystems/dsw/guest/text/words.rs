//! What the text service in an app and the agent say to each other. Each has a window that nobody sees, and what is said
//! is the data of one message to it (`WM_COPYDATA`), so that it needs no thread, no pipe and nothing that is asked again and
//! again. What comes from the other one may be anybody's: what does not read as one of these is nothing.

/// The class of the agent's window.
pub const AGENT: &str = "DswTextAgent";
/// That of the service's in each thread of an app that takes text.
pub const SERVICE: &str = "DswTextService";

/// The agent has text for this one (to the service, and nothing with it).
pub const THERE_IS: u32 = 0x8001;
/// The service is ready for it (to the agent, with the service's window). The text comes before this is answered.
pub const ASKS: u32 = 0x8002;
/// The same as [`THERE_IS`], as a key that no keyboard has and that means nothing to Windows or an app. An input method puts
/// text into an app of the older way as it takes a key, and at no other time.
pub const KEY: u16 = 0xe8;

// What a message with data is.
pub const TEXT: usize = 0x4453_5401;
pub const EDITOR: usize = 0x4453_5402;
pub const DONE: usize = 0x4453_5403;
/// Why a change could not be done (UTF-8), for whoever reads the log.
pub const WHY: usize = 0x4453_5404;

/// The most text of one of these, in units of UTF-16.
pub const LONGEST: usize = 4096;
/// The most text beside the selection that is told of, on each side.
pub const BESIDE: usize = 1024;

/// A change of the text where the user types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// What is composed is `text` now, with the cursor so many units behind its beginning. Nothing of it is left when it is
    /// empty.
    Composes { text: Vec<u16>, cursor: u32 },
    /// It is typed, in the place of what is composed.
    Types { text: Vec<u16> },
    /// So much goes before the cursor and behind it, beside what is composed.
    Deletes { before: u32, after: u32 },
}

fn words(all: &[u32], text: &[u16]) -> Vec<u8> {
    let words = all.iter().flat_map(|word| word.to_le_bytes());
    words
        .chain(text.iter().flat_map(|unit| unit.to_le_bytes()))
        .collect()
}

/// The first `N` words of `bytes`, and the text behind them.
fn read<const N: usize>(bytes: &[u8]) -> Option<([u32; N], Vec<u16>)> {
    let (head, text) = bytes.split_at_checked(N * 4)?;
    if text.len() % 2 != 0 || text.len() > LONGEST * 2 {
        return None;
    }
    let mut all = [0; N];
    for (word, bytes) in all.iter_mut().zip(head.chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().ok()?);
    }
    let units = text.chunks_exact(2);
    let units = units.map(|two| u16::from_le_bytes([two[0], two[1]]));
    Some((all, units.collect()))
}

impl Change {
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            Change::Composes { text, cursor } => words(&[1, *cursor, 0], text),
            Change::Types { text } => words(&[2, 0, 0], text),
            Change::Deletes { before, after } => words(&[3, *before, *after], &[]),
        }
    }

    pub fn read(bytes: &[u8]) -> Option<Change> {
        let ([kind, one, other], text) = read(bytes)?;
        match kind {
            1 if one as usize <= text.len() => Some(Change::Composes { text, cursor: one }),
            2 if !text.is_empty() => Some(Change::Types { text }),
            3 => Some(Change::Deletes {
                before: one,
                after: other,
            }),
            _ => None,
        }
    }
}

/// What kind of text is taken, numbered as the host has the kinds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    /// None: whoever is there reads keys.
    #[default]
    None = 1,
    Text = 2,
    Password = 3,
    Number = 4,
    Pin = 5,
    Phone = 6,
    Email = 7,
    Url = 8,
    Search = 12,
}

impl Kind {
    const ALL: [Kind; 9] = [
        Kind::None,
        Kind::Text,
        Kind::Password,
        Kind::Number,
        Kind::Pin,
        Kind::Phone,
        Kind::Email,
        Kind::Url,
        Kind::Search,
    ];
}

/// The place where the user types. Offsets are in units from the beginning of all the text that the app has there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editor {
    /// The app's window that it is in, by its handle: the whole one, not the field.
    pub window: u32,
    pub kind: Kind,
    /// The text around the selection, and where it begins.
    pub text: Vec<u16>,
    pub start: u32,
    pub selection: (u32, u32),
    /// What is composed. Nothing where both are equal.
    pub composed: (u32, u32),
    /// Where the cursor is on the screen: left, top, right and bottom. `None` while the app does not know.
    pub cursor: Option<[i32; 4]>,
}

impl Editor {
    pub fn bytes(&self) -> Vec<u8> {
        let cursor = self.cursor.unwrap_or_default().map(|side| side as u32);
        let head = [
            self.window,
            self.kind as u32,
            self.start,
            self.selection.0,
            self.selection.1,
            self.composed.0,
            self.composed.1,
            self.cursor.is_some().into(),
            cursor[0],
            cursor[1],
            cursor[2],
            cursor[3],
        ];
        words(&head, &self.text)
    }

    pub fn read(bytes: &[u8]) -> Option<Editor> {
        let (head, text) = read::<12>(bytes)?;
        let kind = Kind::ALL.into_iter().find(|kind| *kind as u32 == head[1])?;
        let (start, end) = (head[2], head[2].checked_add(text.len() as u32)?);
        let is_inside = |from: u32, to: u32| start <= from.min(to) && from.max(to) <= end;
        let is_right = is_inside(head[3], head[4])
            && (head[5] == head[6] || head[5] < head[6] && is_inside(head[5], head[6]));
        let cursor = [head[8], head[9], head[10], head[11]].map(|side| side as i32);
        is_right.then_some(Editor {
            window: head[0],
            kind,
            text,
            start,
            selection: (head[3], head[4]),
            composed: (head[5], head[6]),
            cursor: (head[7] != 0).then_some(cursor),
        })
    }
}

/// The part of `text` from `from` to `to` that is at most so long on each side of them, cut where no letter is cut: where
/// it begins, and where it ends.
pub fn around(text: &[u16], from: usize, to: usize) -> (usize, usize) {
    let is_second = |at: usize| {
        text.get(at)
            .is_some_and(|unit| (0xDC00..0xE000).contains(unit))
    };
    let mut first = from.saturating_sub(BESIDE);
    let mut last = to.saturating_add(BESIDE).min(text.len());
    first += usize::from(first > 0 && is_second(first));
    last -= usize::from(last > to && is_second(last));
    (first, last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn w_fr6_a_change_arrives_as_it_was_and_anything_else_is_none() {
        let text = units("안녕");
        for change in [
            Change::Composes {
                text: text.clone(),
                cursor: 2,
            },
            Change::Composes {
                text: Vec::new(),
                cursor: 0,
            },
            Change::Types { text: text.clone() },
            Change::Deletes {
                before: 3,
                after: 1,
            },
        ] {
            assert_eq!(Change::read(&change.bytes()), Some(change));
        }
        let wrong = Change::Composes {
            text: text.clone(),
            cursor: 3,
        };
        assert_eq!(Change::read(&wrong.bytes()), None);
        assert_eq!(
            Change::read(&Change::Types { text: Vec::new() }.bytes()),
            None
        );
        assert_eq!(Change::read(&[1, 0, 0]), None);
        assert_eq!(Change::read(&words(&[9, 0, 0], &[])), None);
        let long = Change::Types {
            text: vec![65; LONGEST + 1],
        };
        assert_eq!(Change::read(&long.bytes()), None);
    }

    #[test]
    fn w_fr6_where_the_user_types_arrives_as_it_was_and_never_outside_its_text() {
        let editor = Editor {
            window: 0x1_0203,
            kind: Kind::Search,
            text: units("가나다"),
            start: 10,
            selection: (13, 11),
            composed: (11, 13),
            cursor: Some([-5, 20, -4, 40]),
        };
        assert_eq!(Editor::read(&editor.bytes()), Some(editor.clone()));
        let none = Editor::default();
        assert_eq!(Editor::read(&none.bytes()), Some(none));
        for change in [
            (|it| it.selection.0 = 14) as fn(&mut Editor),
            |it| it.selection.1 = 9,
            |it| it.composed = (13, 11),
            |it| it.composed = (11, 14),
            |it| it.start = u32::MAX,
        ] {
            let mut wrong = editor.clone();
            change(&mut wrong);
            assert_eq!(Editor::read(&wrong.bytes()), None, "{wrong:?}");
        }
    }

    #[test]
    fn w_fr6_what_is_told_of_a_long_text_is_around_the_cursor_and_cuts_no_letter() {
        let long = units(&"😀".repeat(3000));
        let (first, last) = around(&long, 3001, 3001);
        assert!(first % 2 == 0 && last % 2 == 0);
        assert!(3001 - first <= BESIDE && last - 3001 <= BESIDE);
        assert_eq!(around(&units("short"), 2, 3), (0, 5));
    }
}
