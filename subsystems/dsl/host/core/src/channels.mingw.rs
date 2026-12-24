//! Named pipes, which are in no folder. Their names have a number of the state's folder, which
//! Windows finds in whatever case it is written.

use std::io;
use std::path::Path;

use dsx_base::number::number;

pub fn place(state: &Path, name: &str) -> String {
    let state = state.to_string_lossy().to_lowercase();
    format!(r"\\.\pipe\dsl-{:016x}-{name}", number(state.as_bytes()))
}

pub fn link(state: &Path, name: &str) -> String {
    place(state, &format!("link-{name}"))
}

pub fn make_folders(_state: &Path) -> io::Result<()> {
    Ok(())
}
