//! What a Windows host does for DSW's sandbox.
//!
//! An app is shut in by an AppContainer and a job, which the host's kernel enforces: it reaches no
//! file, key, program, network or device that was not opened to it. What it installs is in the
//! container's own folder and under one key of the user's, and a library in each of its programs
//! (`dsw-inside`) sends it there. Nothing is installed on the host for an app, so removing those
//! two and the container removes the app.
//!
//! - [`container`]: the container and what it may use.
//! - [`keys`]: the app's keys, and what its programs report through them.
//! - [`store`]: the app's files, and what is written down of each app.
//! - [`copies`]: starting a program of a folder the user opened to the app.
//! - [`entries`]: the app in the host's start menu and in its list of installed apps.
//! - [`launch`]: running a program inside, and hearing when it and all it started are gone.
//! - [`offered`]: opening files of the folders the user opened to the app.
//! - [`notice`]: the dialogs for an app that cannot run here, and for what failed.
//! - [`installing`]: installing in a program of its own, which stays while the app goes on.
//! - `shown_before`: what the desktop kept of an app that is removed.
//! - [`variables`]: the variables an app starts with.
//! - [`host`]: all of it for `dsw-host-core`.
#![cfg(windows)]

pub mod container;
pub mod copies;
pub mod entries;
pub mod host;
pub mod installing;
pub mod keys;
pub mod launch;
pub mod notice;
pub mod offered;
mod shown_before;
pub mod store;
pub mod variables;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// What the last call failed with, after what was being done.
fn failed(doing: &str) -> String {
    format!("{doing}: {}", std::io::Error::last_os_error())
}
