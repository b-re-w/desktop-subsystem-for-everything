//! How the host tells the guest which of its folders and drives each distribution sees: words of
//! the kernel's command line, since the distributions start with them. What changes while they run
//! comes as the same words in a message.

use dsx_base::percent::decode_text;

/// The name the kernel mounts the host's drives by.
pub const DRIVES: &str = "drives";

/// What the name begins with that the kernel mounts a folder of the host by.
pub const FOLDER: &str = "share-";

const DRIVES_WORD: &str = "dsl.mnt=";
const FOLDER_WORD: &str = "dsl.share=";

/// A path as a `mountinfo` writes it, without the octal numbers that stand for its blanks.
pub fn plain(path: &str) -> String {
    let blanks = [
        ("\\040", " "),
        ("\\011", "\t"),
        ("\\012", "\n"),
        ("\\134", "\\"),
    ];
    blanks
        .iter()
        .fold(path.to_owned(), |text, (from, to)| text.replace(from, to))
}

/// Where a folder of the host is in the user's home.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// One of the home's standard folders, by the name programs know it by (`Documents`).
    Standard(String),
    /// A folder of this name in the home.
    Named(String),
}

/// One thing of the host's that one distribution sees.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Seen {
    /// Every drive, under `/mnt`.
    Drives { distribution: String },
    /// The folder that the kernel mounts by the name `folder`.
    Folder {
        distribution: String,
        folder: String,
        place: Place,
    },
}

fn escaped(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `name` is one name of a folder, and no way to another one.
fn is_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

impl Seen {
    pub fn distribution(&self) -> &str {
        match self {
            Seen::Drives { distribution } | Seen::Folder { distribution, .. } => distribution,
        }
    }

    pub fn word(&self) -> String {
        match self {
            Seen::Drives { distribution } => format!("{DRIVES_WORD}{distribution}"),
            Seen::Folder {
                distribution,
                folder,
                place,
            } => {
                let place = match place {
                    Place::Standard(name) => format!("+{}", escaped(name)),
                    Place::Named(name) => escaped(name),
                };
                format!("{FOLDER_WORD}{distribution}:{folder}:{place}")
            }
        }
    }

    /// What `word` says; `None` for another word, or one that names no folder.
    pub fn parse(word: &str) -> Option<Seen> {
        if let Some(distribution) = word.strip_prefix(DRIVES_WORD) {
            let distribution = distribution.to_owned();
            return is_name(&distribution).then_some(Seen::Drives { distribution });
        }
        let mut parts = word.strip_prefix(FOLDER_WORD)?.split(':');
        let (distribution, folder, place) = (parts.next()?, parts.next()?, parts.next()?);
        let place = match place.strip_prefix('+') {
            Some(name) => Place::Standard(decode_text(name)?),
            None => Place::Named(decode_text(place)?),
        };
        let (Place::Standard(name) | Place::Named(name)) = &place;
        let whole = parts.next().is_none()
            && is_name(name)
            && is_name(distribution)
            && folder.starts_with(FOLDER)
            && is_name(folder);
        whole.then(|| Seen::Folder {
            distribution: distribution.to_owned(),
            folder: folder.to_owned(),
            place,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr21_the_guest_reads_the_folders_the_host_wrote() {
        let folder = |place| Seen::Folder {
            distribution: "ubuntu-26.04".into(),
            folder: "share-1a2b".into(),
            place,
        };
        for seen in [
            Seen::Drives {
                distribution: "zorin-18-core".into(),
            },
            folder(Place::Standard("Documents".into())),
            folder(Place::Named("내 작업: 50%".into())),
        ] {
            let word = seen.word();
            assert!(!word.contains(' '), "{word}");
            assert_eq!(Seen::parse(&word), Some(seen));
        }
    }

    #[test]
    fn x_fr21_a_word_never_leads_out_of_the_home() {
        for word in [
            "quiet",
            "dsl.mnt=",
            "dsl.share=a:share-1:..",
            "dsl.share=a:share-1:%2E%2E%2Fetc",
            "dsl.share=a:share-1:",
            "dsl.share=a:distro-b:x",
            "dsl.share=a:share-1:x:y",
        ] {
            assert_eq!(Seen::parse(word), None, "{word}");
        }
    }
}
