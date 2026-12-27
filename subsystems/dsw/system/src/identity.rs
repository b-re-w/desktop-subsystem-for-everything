//! Whether a file is still the one that was looked at before, and as it was then, without reading it.

use std::fs::File;
use std::io;

#[cfg(windows)]
#[path = "identity.mingw.rs"]
mod host;
#[cfg(unix)]
#[path = "identity.posix.rs"]
mod host;

/// Which file `file` is and how it is now, in one word: its disk and its number there, its length, and when it and what
/// the disk says of it last changed. Whoever writes to it changes the last of these, whatever they set the others to.
pub fn of(file: &File) -> io::Result<String> {
    host::of(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn w_fr4_a_file_that_was_written_to_or_replaced_is_another_one() {
        let path = std::env::temp_dir().join(format!("dsw-identity-{}", std::process::id()));
        let now = || of(&File::open(&path).unwrap()).unwrap();
        fs::write(&path, "one").unwrap();
        let first = now();
        assert!(!first.contains(char::is_whitespace));
        assert_eq!(now(), first);
        fs::write(&path, "longer").unwrap();
        let second = now();
        assert_ne!(second, first);
        let other = path.with_extension("new");
        fs::write(&other, "longer").unwrap();
        fs::rename(&other, &path).unwrap();
        assert_ne!(now(), second);
        fs::remove_file(path).unwrap();
    }
}
