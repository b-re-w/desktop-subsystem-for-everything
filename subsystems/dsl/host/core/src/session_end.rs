//! The host asks the service to end: the user signs out, the computer shuts down, or the host's
//! service manager stops it. The guest is then powered off, and each distribution shuts down.

#[cfg(windows)]
#[path = "session_end.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "session_end.native.rs"]
mod host;

pub use host::listen;
