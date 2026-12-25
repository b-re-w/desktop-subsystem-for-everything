//! How much of the host's disk a distribution takes. Its disk for what changes is a file that has
//! room only for what was written, so its length says nothing.

use std::io;
use std::path::Path;

use crate::kernel::CONTENTS_FOLDER;

#[cfg_attr(windows, path = "disk_use.mingw.rs")]
#[cfg_attr(not(windows), path = "disk_use.native.rs")]
mod host;

/// The bytes that the files in `folder` take on the host's disk.
pub fn taken(folder: &Path) -> io::Result<u64> {
    let mut bytes = 0;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if entry.file_name() == CONTENTS_FOLDER {
            // Those may be many, and the core counts them without opening each.
            bytes += dsx_files::folder::held(&entry.path())?;
        } else if kind.is_dir() {
            bytes += taken(&entry.path())?;
        } else if kind.is_file() {
            bytes += host::allocated(&entry.path())?;
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr13_the_disk_is_what_was_written_and_not_how_long_the_file_is() {
        let folder = std::env::temp_dir().join(format!("dsl-disk-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("data")).unwrap();
        crate::blank_disk::make(&folder.join("data/data.img"), 1 << 40).unwrap();
        std::fs::write(folder.join("system"), vec![7; 2 << 20]).unwrap();
        let contents = folder.join("files/contents/0");
        std::fs::create_dir_all(&contents).unwrap();
        std::fs::write(contents.join("c"), vec![7; 1 << 20]).unwrap();
        let bytes = taken(&folder).unwrap();
        assert!((3 << 20..64 << 20).contains(&bytes), "{bytes}");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
