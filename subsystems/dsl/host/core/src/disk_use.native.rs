//! The room a file takes, as the host's file system counts it.

use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub fn allocated(path: &Path) -> io::Result<u64> {
    // In units of 512 bytes, whatever the file system's own are.
    Ok(std::fs::symlink_metadata(path)?.blocks() * 512)
}
