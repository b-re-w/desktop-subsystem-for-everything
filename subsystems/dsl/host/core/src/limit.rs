//! The most that a distribution's files may take of the host's drive, when the user set one.
//!
//! The guest's kernel keeps the count while the distribution runs, and is told at the start how much the
//! files take then. A distribution without a limit is never counted.

use std::io;
use std::path::Path;

use dsl_base_protocol::files::{LIMIT_IS, LIMIT_LINK, LIMIT_NONE, LIMIT_UNKNOWN};
use dsx_files::file_write::replace_on_disk;
use dsx_files::folder::held;
use dsx_process::link_listener::Carries;
use dsx_transport::{Closer, Connection, Listener};

use crate::channels::{self, Caller};
use crate::kernel::CONTENTS_FOLDER;
use crate::{install, layout};

/// The limit of the distribution `id`, if it has one.
pub fn read(state: &Path, id: &str) -> io::Result<Option<u64>> {
    let text = match std::fs::read_to_string(layout::limit(state, id)) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        text => text?,
    };
    let limit = text.trim().parse().ok().filter(|limit| *limit > 0);
    limit
        .map(Some)
        .ok_or_else(|| io::Error::other("its limit is no number of bytes"))
}

/// Sets the limit from the next start on, or takes it away.
pub fn write(state: &Path, id: &str, limit: Option<u64>) -> io::Result<()> {
    let path = layout::limit(state, id);
    match limit {
        Some(limit) => replace_on_disk(&path, format!("{limit}\n").as_bytes(), "new"),
        None => match std::fs::remove_file(&path) {
            Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why),
            _ => Ok(()),
        },
    }
}

/// A size as WSL takes it: a number with `MB`, `GB` or `TB`, or its first letter, each 1024 of the one
/// before. A number alone is bytes.
pub fn parse(text: &str) -> Result<u64, String> {
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let shift = match text[digits.len()..].to_ascii_uppercase().as_str() {
        "" | "B" => Some(0),
        "M" | "MB" => Some(20),
        "G" | "GB" => Some(30),
        "T" | "TB" => Some(40),
        _ => None,
    };
    let bytes = shift.zip(digits.parse::<u64>().ok());
    bytes
        .and_then(|(shift, number)| number.checked_mul(1 << shift))
        .filter(|bytes| *bytes > 0)
        .ok_or_else(|| format!("a limit is a size such as 50GB, or none, and not {text}"))
}

/// Tells the guest of each distribution that starts what its limit is and what its files take, until the
/// closer is used. Gives the link for the kernel's program.
pub fn serve(state: &Path) -> Result<((String, String), Closer), String> {
    let place = channels::link(state, LIMIT_LINK);
    let mut listener = channels::bind(&place, Carries::Frames, Caller::Guest)?;
    let closer = listener.closer();
    let state = state.to_owned();
    let answering = move || {
        while let Ok(guest) = listener.accept(None) {
            let state = state.clone();
            // Many files take a while to count, and another distribution may start meanwhile.
            let answer = std::thread::Builder::new()
                .name("dsl-limit".into())
                .spawn(move || answer(&state, guest));
            if let Err(why) = answer {
                eprintln!("dsl: a distribution is not told its limit, and does not start: {why}");
            }
        }
    };
    std::thread::Builder::new()
        .name("dsl-limits".into())
        .spawn(answering)
        .map_err(|why| why.to_string())?;
    Ok(((LIMIT_LINK.to_owned(), place), closer))
}

fn answer(state: &Path, mut guest: Box<dyn Connection>) {
    let Ok(asked) = guest.recv(None) else {
        return;
    };
    let (what, text) = match std::str::from_utf8(&asked) {
        Ok(id) if install::read_installed(state).contains(id) => match of(state, id) {
            Ok(None) => (LIMIT_NONE, String::new()),
            Ok(Some((limit, used))) => (LIMIT_IS, format!("{limit} {used}")),
            Err(why) => (LIMIT_UNKNOWN, why.to_string()),
        },
        _ => (LIMIT_UNKNOWN, "there is no such distribution".to_owned()),
    };
    // A guest that is gone needs no answer.
    let _ = guest.send(&[&[what], text.as_bytes()].concat());
}

/// The limit and what the files take now. Nothing writes to them: the guest mounts them only once it
/// knows.
fn of(state: &Path, id: &str) -> io::Result<Option<(u64, u64)>> {
    let Some(limit) = read(state, id)? else {
        return Ok(None);
    };
    let used = held(&layout::data(state, id).join(CONTENTS_FOLDER))?;
    Ok(Some((limit, used)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr15_a_limit_is_a_size_as_people_write_it() {
        for (text, bytes) in [
            ("50GB", 50 << 30),
            ("50g", 50 << 30),
            ("512M", 512 << 20),
            ("2TB", 2 << 40),
            ("4096", 4096),
        ] {
            assert_eq!(parse(text), Ok(bytes), "{text}");
        }
        for text in [
            "",
            "GB",
            "0",
            "-1GB",
            "1.5GB",
            "5XB",
            "99999999999TB",
            "10 GB",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn l_fr15_a_distribution_has_no_limit_until_the_user_sets_one() {
        let state = std::env::temp_dir().join(format!("dsl-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let folder = layout::data(&state, "b").join(CONTENTS_FOLDER).join("0");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("c"), [7; 5000]).unwrap();
        assert_eq!(of(&state, "b").unwrap(), None);
        write(&state, "b", Some(5 << 30)).unwrap();
        assert_eq!(of(&state, "b").unwrap(), Some((5 << 30, 8192)));
        assert_eq!(of(&state, "a").unwrap(), None);
        write(&state, "b", None).unwrap();
        write(&state, "b", None).unwrap();
        assert_eq!(of(&state, "b").unwrap(), None);
        std::fs::remove_dir_all(&state).unwrap();
    }
}
