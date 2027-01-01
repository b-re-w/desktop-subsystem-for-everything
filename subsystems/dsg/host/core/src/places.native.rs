//! `$XDG_DATA_HOME/dsg`, or `~/.local/share/dsg`, with the service's sockets in it.

use std::fs::Permissions;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub fn state() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|data| data.join("dsg"))
}

pub fn place(state: &Path, name: &str) -> String {
    state.join("run").join(name).display().to_string()
}

pub fn make_folders(state: &Path) -> io::Result<()> {
    std::fs::create_dir_all(state.join("run"))?;
    std::fs::set_permissions(state, Permissions::from_mode(0o700))
}
