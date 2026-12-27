//! A file of the host shown as memory of this process, to be read: a table that is looked into here and there.
//!
//! The pages are the host's own cache of the file. They come when they are read and the host takes them back when it
//! needs the room, so a file that is mostly not read takes next to no memory however long it is.

use std::fs::File;
use std::io::{self, Result};

#[cfg_attr(windows, path = "shown_file.mingw.rs")]
#[cfg_attr(unix, path = "shown_file.posix.rs")]
mod host;

/// All of a file, as it was long when this was made.
pub struct ShownFile(host::View);

impl ShownFile {
    /// Shows `file`, which has at least one byte.
    ///
    /// # Safety
    ///
    /// Nobody writes to the file or makes it shorter as long as this is there: what is read here is taken for bytes that
    /// do not change.
    pub unsafe fn of(file: &File) -> Result<Self> {
        let len = usize::try_from(file.metadata()?.len());
        let len = len.ok().filter(|len| *len > 0);
        let len = len.ok_or(io::ErrorKind::InvalidInput)?;
        host::View::of(file, len).map(Self)
    }
}

impl AsRef<[u8]> for ShownFile {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_nfr4_a_file_that_is_shown_has_its_bytes_and_its_length() {
        let path = std::env::temp_dir().join(format!("dsx-shown-{}", std::process::id()));
        for len in [1usize, 4096, 70_001] {
            let bytes: Vec<u8> = (0..len).map(|at| (at * 7 + at / 4096) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            // SAFETY: nobody else knows the file.
            let shown = unsafe { ShownFile::of(&File::open(&path).unwrap()) }.unwrap();
            assert!(shown.as_ref() == bytes);
        }
        std::fs::write(&path, "").unwrap();
        // SAFETY: as above.
        assert!(unsafe { ShownFile::of(&File::open(&path).unwrap()) }.is_err());
        std::fs::remove_file(path).unwrap();
    }
}
