//! `%LOCALAPPDATA%\DSG`, and named pipes, which are in no folder. Their names have a number of the state's
//! folder, which Windows finds in whatever case it is written.

use std::io;
use std::path::{Path, PathBuf};

use dsx_base::number::number;
use dsx_base::user_folders::{own_folder, UserFolder};

pub fn state() -> Option<PathBuf> {
    Some(own_folder(UserFolder::LocalAppData).ok()?.join("DSG"))
}

pub fn place(state: &Path, name: &str) -> String {
    let state = state.to_string_lossy().to_lowercase();
    format!(r"\\.\pipe\dsg-{:016x}-{name}", number(state.as_bytes()))
}

/// A pipe goes with the program that had it.
pub fn forget(_state: &Path, _place: &str) {}

pub fn make_folders(state: &Path) -> io::Result<()> {
    std::fs::create_dir_all(state)
}
