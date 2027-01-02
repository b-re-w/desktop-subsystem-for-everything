//! The container of the host that DSL's kernel and every guest process run in. The kernel is not
//! started outside it: a host that cannot make it runs no guest.

#[cfg(windows)]
#[path = "container.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "container.native.rs"]
mod host;

pub use host::*;

/// Begins to make this user's container beside everything else of a start, and keeps it. Its kernel's program would
/// else make it first and wait for that.
#[cfg(windows)]
pub fn keep() -> std::io::Result<dsx_process::contain::Kept> {
    Ok(dsx_process::contain::Kept::begin(name()?))
}
