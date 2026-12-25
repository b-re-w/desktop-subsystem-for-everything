//! Where DSL keeps a user's state on Windows: `%LOCALAPPDATA%\DSL`.

use std::path::PathBuf;

use dsx_base::user_folders::{own_folder, UserFolder};

/// The folder of the user's state: that of the user the program runs as, whoever started it.
pub fn state() -> Option<PathBuf> {
    let local = own_folder(UserFolder::LocalAppData).ok()?;
    Some(local.join("DSL"))
}
