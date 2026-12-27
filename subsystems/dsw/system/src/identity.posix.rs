use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;

pub(super) fn of(file: &File) -> io::Result<String> {
    let told = file.metadata()?;
    Ok(format!(
        "{:x}-{:x}-{:x}-{:x}.{:x}-{:x}.{:x}",
        told.dev(),
        told.ino(),
        told.size(),
        told.mtime(),
        told.mtime_nsec(),
        told.ctime(),
        told.ctime_nsec()
    ))
}
