//! Has what a program without a terminal says go to a file.

use std::fs::File;
use std::io;

#[cfg(windows)]
#[path = "log.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "log.native.rs"]
mod host;

/// Has this process's output and errors, and those of the programs it starts, go to `file`.
pub fn say_to(file: File) -> io::Result<()> {
    host::say_to(file)
}
