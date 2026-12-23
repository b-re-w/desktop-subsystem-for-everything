//! Where DSL keeps a user's state on Linux: `$XDG_DATA_HOME/dsl`, or `~/.local/share/dsl`.

use std::path::PathBuf;

/// The folder of the user's state.
pub fn state() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .map(|data| data.join("dsl"))
}
