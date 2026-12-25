//! The container of the host that DSL's kernel and every guest process run in. The kernel is not
//! started outside it: a host that cannot make it runs no guest.

#[cfg(windows)]
#[path = "container.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "container.native.rs"]
mod host;

pub use host::*;
