//! Unix sockets in the user's state.

use std::fs::Permissions;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn folder(state: &Path) -> PathBuf {
    state.join("run")
}

fn links(state: &Path) -> PathBuf {
    folder(state).join("links")
}

pub fn place(state: &Path, name: &str) -> String {
    folder(state).join(name).display().to_string()
}

pub fn link(state: &Path, name: &str) -> String {
    links(state).join(name).display().to_string()
}

pub fn links_folder(state: &Path) -> Option<PathBuf> {
    Some(links(state))
}

pub fn make_folders(state: &Path) -> io::Result<()> {
    std::fs::create_dir_all(links(state))?;
    std::fs::set_permissions(folder(state), Permissions::from_mode(0o700))
}
