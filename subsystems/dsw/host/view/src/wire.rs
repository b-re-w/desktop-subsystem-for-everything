//! How a program inside asks the host's program for a file of a folder the user opened to the
//! app, and what of it is allowed. The kernel refuses the app every file there, so no rule is
//! written on the user's files: the host's program opens each one and hands the open file over.

/// The rights to a file, as the kernel numbers them.
pub mod access {
    pub const WRITE_DATA: u32 = 0x2;
    pub const APPEND_DATA: u32 = 0x4;
    pub const WRITE_EA: u32 = 0x10;
    pub const DELETE_CHILD: u32 = 0x40;
    pub const WRITE_ATTRIBUTES: u32 = 0x100;
    pub const DELETE: u32 = 0x1_0000;
    pub const WRITE_DAC: u32 = 0x4_0000;
    pub const WRITE_OWNER: u32 = 0x8_0000;
    pub const SYSTEM_SECURITY: u32 = 0x100_0000;
    pub const MAXIMUM_ALLOWED: u32 = 0x200_0000;
    pub const GENERIC_ALL: u32 = 0x1000_0000;
    pub const GENERIC_WRITE: u32 = 0x4000_0000;

    /// Any right that changes a file or what is known of it.
    pub const CHANGES: u32 = WRITE_DATA
        | APPEND_DATA
        | WRITE_EA
        | DELETE_CHILD
        | WRITE_ATTRIBUTES
        | DELETE
        | WRITE_DAC
        | WRITE_OWNER
        | SYSTEM_SECURITY
        | GENERIC_ALL
        | GENERIC_WRITE;
    /// Every right that changes a file, and none to who may use it.
    pub const ALL_CHANGES: u32 =
        WRITE_DATA | APPEND_DATA | WRITE_EA | DELETE_CHILD | WRITE_ATTRIBUTES | DELETE;
    /// Reading and running a file (`FILE_GENERIC_READ | FILE_GENERIC_EXECUTE`).
    pub const READS: u32 = 0x12_00A9;
    /// The rights to who may use a file. An app never gets them on the user's files.
    pub const RULES: u32 = WRITE_DAC | WRITE_OWNER | SYSTEM_SECURITY;
}

/// To open a file only if it is there (`FILE_OPEN`).
pub const OPEN: u32 = 1;
/// To delete the file with its last handle.
const DELETE_ON_CLOSE: u32 = 0x1000;
/// To name the file by its number, which says nothing of the folder it is in.
const BY_NUMBER: u32 = 0x2000;

/// More about how a file is opened comes in a structure of its own
/// (`FILE_CONTAINS_EXTENDED_CREATE_INFORMATION`), which begins with a number of 64 bits. Without the
/// structure the kernel refuses this option.
pub const EXTENDED: u32 = 0x1000_0000;
/// Of that number: the file is opened to be copied, and is what is copied or the copy
/// (`EX_CREATE_FLAG_FILE_SOURCE_OPEN_FOR_COPY`, `EX_CREATE_FLAG_FILE_DEST_OPEN_FOR_COPY`).
pub const COPIES: u64 = 0x1 | 0x2;

/// What a program inside asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// To open or make a file, with the kernel's own numbers for how.
    Open {
        path: String,
        access: u32,
        attributes: u32,
        share: u32,
        disposition: u32,
        options: u32,
        /// What the structure behind [`EXTENDED`] begins with; 0 without one.
        extended: u64,
    },
    /// To give the open file `file` of the asking process the name `path`, or with `link` that
    /// name too.
    Rename {
        file: u64,
        path: String,
        flags: u32,
        link: bool,
    },
}

/// What is answered: the kernel's status, what was done to the file (opened, made), and the open
/// file as the asking process has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Answer {
    pub status: i32,
    pub information: u32,
    pub file: u64,
}

/// The longest question: a path as long as the kernel takes, and what goes with it.
pub const LONGEST: usize = 128 << 10;

impl Ask {
    pub fn bytes(&self) -> Vec<u8> {
        let (numbers, long, path) = match self {
            Ask::Open {
                path,
                access,
                attributes,
                share,
                disposition,
                options,
                extended,
            } => (
                [0, *access, *attributes, *share, *disposition, *options],
                *extended,
                path,
            ),
            Ask::Rename {
                file,
                path,
                flags,
                link,
            } => ([1, *flags, u32::from(*link), 0, 0, 0], *file, path),
        };
        let mut bytes = Vec::with_capacity(32 + path.len());
        for number in numbers {
            bytes.extend_from_slice(&number.to_le_bytes());
        }
        bytes.extend_from_slice(&long.to_le_bytes());
        bytes.extend_from_slice(path.as_bytes());
        bytes
    }

    /// The question in `bytes`, or `None` when it is none.
    pub fn read(bytes: &[u8]) -> Option<Ask> {
        let (head, path) = bytes.split_at_checked(32)?;
        let number =
            |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let long = u64::from(number(24)) | u64::from(number(28)) << 32;
        let path = std::str::from_utf8(path).ok()?.to_owned();
        match number(0) {
            0 => Some(Ask::Open {
                path,
                access: number(4),
                attributes: number(8),
                share: number(12),
                disposition: number(16),
                options: number(20),
                extended: long,
            }),
            1 => Some(Ask::Rename {
                file: long,
                path,
                flags: number(4),
                link: number(8) != 0,
            }),
            _ => None,
        }
    }
}

impl Answer {
    pub fn bytes(&self) -> [u8; 16] {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&self.status.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.information.to_le_bytes());
        bytes[8..].copy_from_slice(&self.file.to_le_bytes());
        bytes
    }

    pub fn read(bytes: &[u8; 16]) -> Answer {
        let [a, b, c, d, e, f, g, h, file @ ..] = *bytes;
        Answer {
            status: i32::from_le_bytes([a, b, c, d]),
            information: u32::from_le_bytes([e, f, g, h]),
            file: u64::from_le_bytes(file),
        }
    }
}

/// The rights a file is opened with, of those asked, in a folder that may be written to or only
/// read; `None` when what is asked is not allowed there.
pub fn allowed(asked: u32, disposition: u32, options: u32, writes: bool) -> Option<u32> {
    if options & BY_NUMBER != 0 || asked & access::RULES != 0 {
        return None;
    }
    let all = access::GENERIC_ALL | access::MAXIMUM_ALLOWED;
    if writes {
        // As much as there is, but for the rules on who may use the file: the user the file is
        // opened for has those too.
        return Some(if asked & all != 0 {
            asked & !all | access::READS | access::ALL_CHANGES
        } else {
            asked
        });
    }
    if asked & access::CHANGES != 0 || disposition != OPEN || options & DELETE_ON_CLOSE != 0 {
        return None;
    }
    Some(if asked & all != 0 {
        asked & !all | access::READS
    } else {
        asked
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_a_question_and_its_answer_arrive_as_they_were_sent() {
        let open = Ask::Open {
            path: r"E:\사진\a.jpg".into(),
            access: 0x8010_0080,
            attributes: 0x80,
            share: 7,
            disposition: OPEN,
            options: 0x60 | EXTENDED,
            extended: COPIES,
        };
        let rename = Ask::Rename {
            file: 0x1_0000_0002,
            path: r"E:\b".into(),
            flags: 1,
            link: true,
        };
        for ask in [open, rename] {
            assert_eq!(Ask::read(&ask.bytes()), Some(ask));
        }
        assert_eq!(Ask::read(&[0; 31]), None);
        assert_eq!(Ask::read(&[9; 40]), None);
        let answer = Answer {
            status: 0xC000_0022_u32 as i32,
            information: 2,
            file: u64::MAX - 1,
        };
        assert_eq!(Answer::read(&answer.bytes()), answer);
    }

    #[test]
    fn w_fr11_a_folder_opened_for_reading_is_only_read() {
        let read = 0x8010_0080;
        assert_eq!(allowed(read, OPEN, 0, false), Some(read));
        assert_eq!(
            allowed(access::MAXIMUM_ALLOWED, OPEN, 0, false),
            Some(access::READS)
        );
        for (access, disposition, options) in [
            (access::GENERIC_WRITE, OPEN, 0),
            (access::DELETE, OPEN, 0),
            (read, 2, 0),
            (read, OPEN, DELETE_ON_CLOSE),
        ] {
            assert_eq!(allowed(access, disposition, options, false), None);
            assert!(allowed(access, disposition, options, true).is_some());
        }
    }

    #[test]
    fn w_fr11_an_app_never_changes_who_may_use_the_users_files() {
        for writes in [false, true] {
            assert_eq!(allowed(access::WRITE_DAC, OPEN, 0, writes), None);
            assert_eq!(allowed(access::WRITE_OWNER, OPEN, 0, writes), None);
            assert_eq!(allowed(1, OPEN, BY_NUMBER, writes), None);
        }
        let all = allowed(access::GENERIC_ALL, OPEN, 0, true).unwrap();
        assert_eq!(all & (access::RULES | access::GENERIC_ALL), 0);
        assert_ne!(all & access::DELETE, 0);
        // With all the kernel would give, a user who owns the file would hand over its rules.
        let most = allowed(access::MAXIMUM_ALLOWED, OPEN, 0, true).unwrap();
        assert_eq!(most & access::MAXIMUM_ALLOWED, 0);
    }
}
