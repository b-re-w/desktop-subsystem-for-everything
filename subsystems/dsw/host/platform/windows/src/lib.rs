//! What a Windows host keeps and shows of the apps of DSW's guest.
//!
//! The guest is a Windows of its own on its own kernel, so what an app installs is there and not here.
//! The host has what was written down of each app, an entry for each of its programs, and nothing else;
//! removing those removes every trace of the app from the host.
//!
//! - [`records`]: what is written down of each app, and its pictures.
//! - [`entries`]: the app in the host's start menu and in its list of installed apps.
//! - `shown_before`: what the desktop kept of an app that is removed.
//! - [`installing`]: installing in a program of its own, which stays while the app goes on.
//! - [`notice`]: the dialog for what failed where no terminal shows it.
//! - [`host`]: all of it for `dsw-host-core`, and the guest that the apps run in.
//! - [`running`]: the guest that runs, which is started for the first program that is opened in it.
//! - [`windows`]: a window here for each window of the guest's apps.
//! - `keys`: the user's keys of the registry that the desktop reads.
#![cfg(windows)]

pub mod entries;
pub mod host;
pub mod installing;
mod keys;
pub mod notice;
pub mod records;
pub mod running;
mod shown_before;
pub mod windows;

/// How a program without a terminal ends. What went wrong was said in the log of the windows, or is said here where a
/// terminal is after all.
pub fn ends(done: Result<(), String>) -> std::process::ExitCode {
    use std::io::Write;
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(why) => {
            let said = dsw_system::kept::folder().and_then(|folder| {
                dsx_window::compositor::log::CompositorLogger::open(folder.join("windows.log"))
            });
            if let Ok(log) = said {
                log.log(&why);
            }
            let _ = writeln!(std::io::stderr(), "{why}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
