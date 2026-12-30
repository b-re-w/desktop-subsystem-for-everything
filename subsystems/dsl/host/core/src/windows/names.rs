//! What the programs of DSL's windows go by, and how they find each other.

use std::path::Path;

use crate::channels;

#[cfg_attr(windows, path = "names.mingw.rs")]
#[cfg_attr(target_os = "macos", path = "names.macos.rs")]
mod host;

pub use host::*;

/// The folder of the user's state, for a program of these.
pub const STATE_ARGUMENT: &str = "--state";

/// Where the window manager is handed the distributions' connections.
pub const FROM_ARGUMENT: &str = "--from";

/// The folder beside the service with the guests' driver for it.
pub const GRAPHICS_FOLDER_HERE: &str = "graphics";

/// Where the apps' window programs connect.
pub fn hosts(state: &Path) -> String {
    channels::place(state, "app-windows")
}

/// Where they say what is dragged over the windows and out of them.
pub fn drags(state: &Path) -> String {
    channels::place(state, "app-drags")
}

/// Where they send what the user does in the windows.
pub fn input(state: &Path) -> String {
    channels::place(state, "app-input")
}
