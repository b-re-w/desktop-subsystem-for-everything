//! A window of the host's terminal program in which the first opening of a distribution asks for
//! its default user, for the settings app, which has no terminal.

use std::path::{Path, PathBuf};

#[cfg_attr(windows, path = "terminal_window.mingw.rs")]
#[cfg_attr(target_os = "linux", path = "terminal_window.linux.rs")]
#[cfg_attr(target_os = "macos", path = "terminal_window.macos.rs")]
mod host;

/// Opens the distribution `id` in a new terminal window, in the user's home there.
pub fn open(state: &Path, id: &str) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|why| why.to_string())?;
    let state = std::path::absolute(state).map_err(|why| why.to_string())?;
    host::open(&program, &state, id)
}

/// The words that open it: the program and what follows it.
fn words(state: &Path, id: &str) -> [PathBuf; 7] {
    [
        "--state".as_ref(),
        state,
        "shell".as_ref(),
        "-d".as_ref(),
        id.as_ref(),
        "--cd".as_ref(),
        "~".as_ref(),
    ]
    .map(Path::to_owned)
}
