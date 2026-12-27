//! What DSL tells the user while something waits for the internet, with two answers to choose from.
//!
//! A program of its own shows it (`dsl-open --notice`), since the service has no window and a dialog takes a
//! thread for itself. That program ends with the user's answer, or as its input does: whoever has something told
//! drops the [`Notice`] when it is no longer so.
//!
//! On Windows it is a dialog in the look of the system's, over the window of the program that it is about when
//! that has one, or a notification for a program at a terminal, which a dialog would be in the way of. On Linux
//! it is the desktop's own notification, as with everything DSL says there, and on macOS an alert.

use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::{ChildStdin, Command, ExitCode, Stdio};

use crate::integration::menu;

#[cfg(target_os = "linux")]
#[path = "notice.linux.rs"]
mod host;
#[cfg(target_os = "macos")]
#[path = "notice.macos.rs"]
mod host;
#[cfg(windows)]
#[path = "notice.mingw.rs"]
mod host;
mod words;

/// The word that has `dsl-open` show one.
pub const WORD: &str = "--notice";

/// How the user answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The first of the two buttons, and the second.
    First,
    Second,
    /// It was closed.
    Closed,
    /// It could not be shown.
    Unseen,
}

impl Answer {
    const CODES: [(Answer, u8); 4] = [
        (Answer::First, 10),
        (Answer::Second, 11),
        (Answer::Closed, 0),
        (Answer::Unseen, 1),
    ];

    fn code(self) -> u8 {
        let found = Self::CODES.iter().find(|(answer, _)| *answer == self);
        found.map_or(1, |(_, code)| *code)
    }

    fn of(code: Option<i32>) -> Self {
        let is_it = |one: &&(Answer, u8)| code == Some(one.1.into());
        let found = Self::CODES.iter().find(is_it);
        found.map_or(Self::Unseen, |(answer, _)| *answer)
    }
}

/// What there is to tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// A program waits for a part of itself or of what it needs: try again, or close the app.
    Waits {
        name: String,
        /// Its distribution, and the number that the others there know it by.
        distribution: String,
        number: u64,
        at_terminal: bool,
    },
    /// An app that the user opens is not on this computer, and so much is to come: open it when there is a
    /// connection, or cancel.
    Absent { name: String, bytes: u64 },
}

impl About {
    fn arguments(&self) -> Vec<String> {
        match self {
            About::Waits {
                name,
                distribution,
                number,
                at_terminal,
            } => vec![
                "waits".to_owned(),
                name.clone(),
                distribution.clone(),
                number.to_string(),
                if *at_terminal { "terminal" } else { "" }.to_owned(),
            ],
            About::Absent { name, bytes } => {
                vec!["absent".to_owned(), name.clone(), bytes.to_string()]
            }
        }
    }

    fn read(arguments: &[String]) -> Option<Self> {
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        Some(match arguments[..] {
            ["waits", name, distribution, number, place] => About::Waits {
                name: name.to_owned(),
                distribution: distribution.to_owned(),
                number: number.parse().ok()?,
                at_terminal: place == "terminal",
            },
            ["absent", name, bytes] => About::Absent {
                name: name.to_owned(),
                bytes: bytes.parse().ok()?,
            },
            _ => return None,
        })
    }
}

/// The words of one, in the user's language.
struct Text {
    title: String,
    body: String,
    first: String,
    second: String,
}

/// Something that the user is told, for as long as this is there.
pub struct Notice(#[allow(dead_code)] ChildStdin);

impl Notice {
    /// Has the user told. `answered` hears the answer, on a thread that sleeps until then, also after this was
    /// dropped. `programs` is the folder of DSL's programs.
    pub fn show(
        programs: &Path,
        about: &About,
        answered: impl FnOnce(Answer) + Send + 'static,
    ) -> Result<Self, String> {
        let program = programs.join(format!("{}{}", menu::OPENER, std::env::consts::EXE_SUFFIX));
        let at = |why: std::io::Error| format!("{}: {why}", program.display());
        let mut child = Command::new(&program)
            .arg(WORD)
            .args(about.arguments())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(at)?;
        let input = child.stdin.take().ok_or("a notice has no input")?;
        std::thread::Builder::new()
            .name("notice".into())
            .spawn(move || {
                let code = child.wait().ok().and_then(|status| status.code());
                answered(Answer::of(code));
            })
            .map_err(|why| why.to_string())?;
        Ok(Self(input))
    }
}

/// Shows what the words after [`WORD`] say, and ends the program with the answer.
pub fn run(arguments: &[OsString]) -> ExitCode {
    let arguments: Vec<String> = (arguments.iter())
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let Some(about) = About::read(&arguments) else {
        return Answer::Unseen.code().into();
    };
    std::thread::spawn(|| {
        // Whoever had it shown says nothing more, and leaves or drops it.
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        host::leave();
        std::process::exit(Answer::Closed.code().into());
    });
    let answer = host::show(&words::text(&about, menu::language()), &about);
    answer.code().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr37_what_there_is_to_tell_reaches_the_program_that_shows_it() {
        let all = [
            About::Waits {
                name: "python3".into(),
                distribution: "ubuntu-24.04".into(),
                number: 812,
                at_terminal: true,
            },
            About::Absent {
                name: "Text Editor".into(),
                bytes: 12 << 20,
            },
        ];
        for about in all {
            assert_eq!(About::read(&about.arguments()), Some(about));
        }
        assert_eq!(About::read(&["absent".into(), "x".into()]), None);
        for (answer, code) in Answer::CODES {
            assert_eq!(answer.code(), code);
            assert_eq!(Answer::of(Some(code.into())), answer);
        }
        // One that crashed told nobody anything.
        assert_eq!(Answer::of(None), Answer::Unseen);
    }
}
