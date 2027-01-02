//! The host asks the service to end: the user signs out, the computer shuts down, or the host's
//! service manager stops it. The guest is then powered off as at `dsl stop --all`.

#[cfg(windows)]
#[path = "session_end.mingw.rs"]
mod host;

#[cfg(not(windows))]
pub use dsx_process::session_end::listen;
#[cfg(windows)]
pub use host::listen;
