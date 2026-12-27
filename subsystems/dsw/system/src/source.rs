//! Which files the guest's system is started from.

use std::path::PathBuf;

use dsw_nt::release::{self, Release};

/// The Windows that this computer runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Windows {
    /// The number of its build, and what its maker calls its release, as it says them itself.
    pub build: String,
    pub name: String,
    /// `Client` for one of a desktop computer.
    pub kind: String,
    /// The edition, as it calls itself: `Professional`.
    pub edition: String,
    /// The folder it is in.
    pub folder: PathBuf,
}

/// What a computer is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// `None` for a computer with another system.
    pub windows: Option<Windows>,
    /// The kind of the computer's own processor, whichever this program is for.
    pub processor: String,
}

/// Where the guest's system comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// This computer's own files, in this folder. They are only read.
    Host {
        folder: PathBuf,
        release: Release,
        edition: String,
    },
    /// An image that the user gets from the system's maker, and why.
    Image { why: String },
}

/// The processor that the guest's kernel is started on.
const PROCESSOR: &str = "x86_64";

/// The source for a computer with these facts. An error where DSW runs on no such computer, whichever
/// files there are.
pub fn choose(facts: &Facts) -> Result<Source, String> {
    if facts.processor != PROCESSOR {
        return Err(format!(
            "DSW starts no system on a processor of the kind {} yet",
            facts.processor
        ));
    }
    let Some(windows) = &facts.windows else {
        return Ok(Source::Image {
            why: "this computer has no Windows of its own whose files could be used".to_owned(),
        });
    };
    if windows.kind != "Client" {
        return Ok(Source::Image {
            why: format!(
                "this computer's Windows is of the kind {}, and DSW starts the one of desktop computers",
                windows.kind
            ),
        });
    }
    Ok(match release::allowed(&windows.build, &windows.name) {
        Ok(release) => Source::Host {
            folder: windows.folder.clone(),
            release,
            edition: windows.edition.clone(),
        },
        Err(why) => Source::Image { why },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(build: &str, name: &str, kind: &str, processor: &str) -> Facts {
        Facts {
            windows: Some(Windows {
                build: build.into(),
                name: name.into(),
                kind: kind.into(),
                edition: "Core".into(),
                folder: r"C:\Windows".into(),
            }),
            processor: processor.into(),
        }
    }

    #[test]
    fn w_fr4_a_computer_with_the_supported_release_uses_its_own_files() {
        let supported = &release::SUPPORTED[0];
        let build = supported.build.to_string();
        let source = choose(&computer(&build, supported.name, "Client", "x86_64")).unwrap();
        let expected = Source::Host {
            folder: r"C:\Windows".into(),
            release: *supported,
            edition: "Core".into(),
        };
        assert_eq!(source, expected);
    }

    #[test]
    fn w_fr4_every_other_computer_needs_an_image_and_says_why() {
        let why = |facts: &Facts| match choose(facts).unwrap() {
            Source::Image { why } => why,
            other => panic!("{other:?}"),
        };
        // The release's own reason, and no second rule.
        let older = why(&computer("26200", "25H2", "Client", "x86_64"));
        assert_eq!(older, release::allowed("26200", "25H2").unwrap_err());
        assert!(why(&computer("26300", "26H2", "Server", "x86_64")).contains("Server"));
        let other = Facts {
            windows: None,
            processor: "x86_64".into(),
        };
        assert!(why(&other).contains("no Windows"));
        assert!(choose(&computer("26300", "26H2", "Client", "aarch64")).is_err());
    }
}
