//! Where DSL keeps a user's state on Windows: `%LOCALAPPDATA%\DSL`.

use std::path::PathBuf;

/// The folder of the user's state.
pub fn state() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("DSL"))
}
