//! Where DSL keeps a user's state on macOS: `~/Library/Application Support/DSL`.

use std::path::PathBuf;

/// The folder of the user's state.
pub fn state() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support/DSL"))
}
