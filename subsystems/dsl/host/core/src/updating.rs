//! Whether DSL's own programs are being replaced or removed, when none of them is to start.
//!
//! The programs, the kernel and the guest's first files only work with the ones they were built
//! with, so setup ends every user's DSL first and says so until the new files are there: in the
//! registry on Windows, and with a file in `/var/run` on Linux and macOS, both of which a restart
//! of the computer clears.

#[cfg(windows)]
#[path = "updating.mingw.rs"]
mod host;
#[cfg(unix)]
#[path = "updating.native.rs"]
mod host;

#[cfg(windows)]
pub use host::{HELD, KEY};

/// An error that says so while they are.
pub fn check() -> Result<(), String> {
    match host::is_held() {
        true => Err("DSL is being updated or removed; try again when setup is done".to_owned()),
        false => Ok(()),
    }
}
