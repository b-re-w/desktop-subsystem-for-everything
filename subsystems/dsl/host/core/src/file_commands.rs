//! What the `dsl` command does with the files of distributions: installs one, and takes one to another
//! folder.

use std::path::Path;

use crate::distros::{self, Processor};
use crate::install::{self, Computer, Source};

pub const USAGE: &str = "dsl install [--from-file <file>] [--location <folder>] [<id>] | \
     dsl move <id> <folder>";

/// Does what `words` say, or gives `None` when they are of no command here.
pub fn run(state: &Path, words: &[&str]) -> Option<Result<(), String>> {
    Some(match words {
        ["install", rest @ ..] => add(state, &InstallWords::parse(rest)?),
        ["move", id, folder] => install::relocate(state, id, Path::new(folder), &mut Computer),
        _ => return None,
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
struct InstallWords<'a> {
    id: Option<&'a str>,
    file: Option<&'a str>,
    location: Option<&'a str>,
}

impl<'a> InstallWords<'a> {
    fn parse(mut words: &[&'a str]) -> Option<InstallWords<'a>> {
        let mut asked = InstallWords::default();
        while let [first, rest @ ..] = words {
            let (given, value, rest) = match (*first, rest) {
                ("--from-file" | "--image", [file, rest @ ..]) => (&mut asked.file, *file, rest),
                ("--location", [folder, rest @ ..]) => (&mut asked.location, *folder, rest),
                (id, rest) if !id.starts_with('-') => (&mut asked.id, id, rest),
                _ => return None,
            };
            if given.replace(value).is_some() {
                return None;
            }
            words = rest;
        }
        Some(asked)
    }
}

/// The distribution a new install has.
fn default_id() -> Result<&'static str, String> {
    distros::offered_on(Processor::host())
        .into_iter()
        .find(|offered| offered.default)
        .map(|offered| offered.id)
        .ok_or_else(|| "DSL has no distribution for this computer".to_owned())
}

fn add(state: &Path, asked: &InstallWords<'_>) -> Result<(), String> {
    let source = Source {
        image: asked.file.map(Path::new),
        location: asked.location.map(Path::new),
    };
    let pin = match (asked.id, source.image) {
        (None, Some(file)) => {
            let sum = install::sum_of(file).map_err(|why| format!("{}: {why}", file.display()))?;
            distros::pin_of_sum(&sum, Processor::host()).ok_or_else(|| {
                format!(
                    "{} is no image of a distribution that DSL offers for this computer",
                    file.display()
                )
            })?
        }
        (id, _) => {
            let id = match id {
                Some(id) => id,
                None => default_id()?,
            };
            distros::offered_pin(id, Processor::host()).map_err(|why| why.to_string())?
        }
    };
    install::install(state, &pin, source, &mut Computer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr14_l_fr15_the_words_of_an_install_come_in_any_order_and_once() {
        let whole = InstallWords {
            id: Some("ubuntu-26.04"),
            file: Some("image.xz"),
            location: Some("D:/linux"),
        };
        for words in [
            [
                "--from-file",
                "image.xz",
                "--location",
                "D:/linux",
                "ubuntu-26.04",
            ],
            [
                "ubuntu-26.04",
                "--location",
                "D:/linux",
                "--image",
                "image.xz",
            ],
        ] {
            assert_eq!(InstallWords::parse(&words).as_ref(), Some(&whole));
        }
        assert_eq!(InstallWords::parse(&[]), Some(InstallWords::default()));
        for words in [&["--location"][..], &["a", "b"], &["--new"]] {
            assert_eq!(InstallWords::parse(words), None);
        }
    }
}
