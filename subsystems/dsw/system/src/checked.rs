//! Which programs of this computer's system were found to be its maker's before, so that a start does not look at every
//! signature again.
//!
//! A line is kept for each: which file it was and how ([`crate::identity`]), and its path. It is in the user's own
//! folder of DSW, where no program of lower rights than the user's writes, and which no guest is given. What a line
//! could make pass is a file of the system's folder, and whoever can write there needs no line.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The name changes when what is looked at does: what was found before is then not enough.
const NAME: &str = "signed-1";
/// How many lines there may be for each file before the old ones are thrown away.
const LINES_A_FILE: usize = 4;

pub struct Checked {
    folder: PathBuf,
    /// By the path of each, in small letters.
    found: Mutex<HashMap<String, String>>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

impl Checked {
    /// Those that are kept in `folder`. What cannot be read is as if it had never been looked at.
    pub fn read(folder: PathBuf) -> Checked {
        let text = fs::read_to_string(folder.join(NAME)).unwrap_or_default();
        let mut found = HashMap::new();
        for line in text.lines() {
            if let Some((identity, path)) = line.split_once(' ') {
                found.insert(path.to_owned(), identity.to_owned());
            }
        }
        if text.lines().count() > found.len() * LINES_A_FILE {
            let lines = found.iter().map(|(path, one)| format!("{one} {path}\n"));
            let fresh = folder.join(format!("{NAME}.new"));
            // Where this fails the old one is still right.
            let _ = fs::write(&fresh, lines.collect::<String>())
                .and_then(|()| fs::rename(&fresh, folder.join(NAME)));
        }
        Checked {
            folder,
            found: Mutex::new(found),
        }
    }

    /// Whether the file at `path` was found to be right as it is now, which is `identity`.
    pub fn has(&self, path: &Path, identity: &str) -> bool {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        found.get(&key(path)).is_some_and(|known| known == identity)
    }

    pub fn add(&self, path: &Path, identity: String) -> Result<(), String> {
        let path = key(path);
        let line = format!("{identity} {path}\n");
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        let file = self.folder.join(NAME);
        fs::create_dir_all(&self.folder)
            .and_then(|()| OpenOptions::new().create(true).append(true).open(&file))
            .and_then(|mut file| file.write_all(line.as_bytes()))
            .map_err(|why| format!("writing {}: {why}", file.display()))?;
        found.insert(path, identity);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr1_what_was_looked_at_is_known_until_the_file_is_another_one() {
        let folder = std::env::temp_dir().join(format!("dsw-checked-{}", std::process::id()));
        let path = Path::new("C:/Windows/A b.sys");
        let read = || Checked::read(folder.clone());
        assert!(!read().has(path, "1-2"));
        read().add(path, "1-2".to_owned()).unwrap();
        assert!(read().has(Path::new("c:/windows/a B.sys"), "1-2"));
        assert!(!read().has(path, "1-3"));
        for number in 3..20 {
            read().add(path, format!("1-{number}")).unwrap();
        }
        assert!(read().has(path, "1-19") && !read().has(path, "1-2"));
        let text = fs::read_to_string(folder.join(NAME)).unwrap();
        assert!(text.lines().count() <= LINES_A_FILE, "{text}");
        // One that is cut off says nothing.
        fs::write(folder.join(NAME), "1-19 c:/windows/a").unwrap();
        assert!(!read().has(path, "1-19"));
        fs::remove_dir_all(folder).unwrap();
    }
}
