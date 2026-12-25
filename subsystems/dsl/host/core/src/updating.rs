//! Whether DSL's own programs are being replaced or removed, when none of them is to start.
//!
//! On Windows a program that runs keeps its file, so setup ends every user's DSL first and says
//! so in the computer's registry until the new files are there. The packages of the other hosts
//! replace a file while its program runs.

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
