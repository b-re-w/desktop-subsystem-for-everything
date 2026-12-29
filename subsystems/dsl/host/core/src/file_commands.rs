//! What the `dsl` command does with the files of distributions: installs one, writes one to a tarball and
//! makes one of it, takes one to another folder, and limits its size.

use std::fs::File;
use std::io::{IsTerminal, Read, Write};
use std::path::Path;

use crate::distros::{self, Processor};
use crate::export::{self, Compress};
use crate::install::{self, size, Computer, Source};
use crate::{import, layout, limit};

pub const USAGE: &str = "dsl install [--json] [--from-file <file>] [--location <folder>] [<id>] | \
     dsl export <id> <file>|- [--gzip|--xz] | dsl import [--location <folder>] <name> <file>|- | \
     dsl move <id> <folder> | dsl limit <id> [<size>|none]";

/// Does what `words` say, or gives `None` when they are of no command here.
pub fn run(state: &Path, words: &[&str]) -> Option<Result<(), String>> {
    Some(match words {
        ["install", rest @ ..] => add(state, &InstallWords::parse(rest)?),
        ["import", "--location", folder, name, file]
        | ["import", name, file, "--location", folder] => {
            take_in(state, name, file, Some(Path::new(folder)))
        }
        ["import", name, file] => take_in(state, name, file, None),
        ["export", id, file, rest @ ..] => {
            let compress = match rest {
                [] => Compress::Not,
                ["--gzip"] => Compress::Gzip,
                ["--xz"] => Compress::Xz,
                _ => return None,
            };
            give_out(state, id, file, compress)
        }
        ["move", id, folder] => {
            install::relocate(state, id, Path::new(folder), &mut Computer::default())
        }
        ["limit", id] => show_limit(state, id),
        ["limit", id, most] => set_limit(state, id, most),
        _ => return None,
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
struct InstallWords<'a> {
    id: Option<&'a str>,
    file: Option<&'a str>,
    location: Option<&'a str>,
    /// Says how far it is as lines of JSON, and stops when its input ends.
    as_json: bool,
}

impl<'a> InstallWords<'a> {
    fn parse(mut words: &[&'a str]) -> Option<InstallWords<'a>> {
        let mut asked = InstallWords::default();
        while let [first, rest @ ..] = words {
            if *first == "--json" {
                if std::mem::replace(&mut asked.as_json, true) {
                    return None;
                }
                words = rest;
                continue;
            }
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
        id: None,
    };
    let pin = match (asked.id, source.image) {
        (None, Some(file)) => {
            let sum = install::sum_of(file).map_err(|why| format!("{}: {why}", file.display()))?;
            distros::pin_of_sum(&sum, Processor::host()).ok_or_else(|| {
                format!(
                    "{} is no image of a distribution that DSL offers for this computer; \
                     `dsl import <name> <file>` makes a distribution of any tarball",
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
    let as_json = asked.as_json;
    if as_json {
        end_with_input()?;
    }
    install::install(state, &pin, source, &mut Computer { as_json })
}

/// Has this program end once its input does: whoever reads its lines stopped it, or is gone however that
/// ended. What was downloaded until then is kept for the next try, as after any other end.
fn end_with_input() -> Result<(), String> {
    let wait = || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(1);
    };
    std::thread::Builder::new()
        .name("input".into())
        .spawn(wait)
        .map(drop)
        .map_err(|why| why.to_string())
}

fn check_installed(state: &Path, id: &str) -> Result<(), String> {
    match install::read_installed(state).contains(id) {
        true => Ok(()),
        false => Err(format!("{id} is not installed")),
    }
}

fn take_in(state: &Path, name: &str, file: &str, location: Option<&Path>) -> Result<(), String> {
    let take = |from: &mut dyn Read, length| {
        import::import(
            state,
            name,
            from,
            length,
            location,
            &mut Computer::default(),
        )
    };
    if file == "-" {
        return take(&mut std::io::stdin().lock(), None);
    }
    let at = |why| format!("{file}: {why}");
    let mut from = File::open(file).map_err(at)?;
    let about = from.metadata().map_err(at)?;
    take(&mut from, about.is_file().then_some(about.len()))
}

fn give_out(state: &Path, id: &str, file: &str, compress: Compress) -> Result<(), String> {
    check_installed(state, id)?;
    let to = (file != "-").then_some(Path::new(file));
    let mut output = std::io::stdout();
    if to.is_none() && output.is_terminal() {
        return Err("a tarball is nothing for a terminal; give a file, or pass it on".to_owned());
    }
    export::export(state, id, to, &mut output, compress)?;
    output.flush().map_err(|why| why.to_string())
}

fn show_limit(state: &Path, id: &str) -> Result<(), String> {
    check_installed(state, id)?;
    let at = |why| format!("{}: {why}", layout::limit(state, id).display());
    match limit::read(state, id).map_err(at)? {
        Some(limit) => println!("{limit} ({})", size(limit)),
        None => println!("none"),
    }
    Ok(())
}

fn set_limit(state: &Path, id: &str, most: &str) -> Result<(), String> {
    check_installed(state, id)?;
    let limit = match most {
        "none" => None,
        most => Some(limit::parse(most)?),
    };
    limit::write(state, id, limit)
        .map_err(|why| format!("{}: {why}", layout::limit(state, id).display()))?;
    eprintln!("dsl: this holds from the next start of {id} on");
    Ok(())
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
            as_json: false,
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
        let told = InstallWords {
            id: Some("ubuntu-26.04"),
            as_json: true,
            ..InstallWords::default()
        };
        for words in [["--json", "ubuntu-26.04"], ["ubuntu-26.04", "--json"]] {
            assert_eq!(InstallWords::parse(&words).as_ref(), Some(&told));
        }
        for words in [
            &["--location"][..],
            &["a", "b"],
            &["--new"],
            &["--json", "--json"],
        ] {
            assert_eq!(InstallWords::parse(words), None);
        }
    }
}
