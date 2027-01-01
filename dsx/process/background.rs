//! Starting a subsystem's service for the program that needs it: a process of the user's that lives on
//! when whoever asked for it ends.
//!
//! macOS is not here: a subsystem's service is a job of launchd's there, which reads it from a file of
//! the subsystem's own.

use std::path::Path;

#[cfg_attr(windows, path = "background.mingw.rs")]
#[cfg_attr(target_os = "linux", path = "background.linux.rs")]
mod host;

pub use host::launch;

/// What is started.
pub struct Launch<'a> {
    pub program: &'a Path,
    pub arguments: Vec<String>,
    /// What the host's list of services calls it.
    pub description: &'a str,
}
