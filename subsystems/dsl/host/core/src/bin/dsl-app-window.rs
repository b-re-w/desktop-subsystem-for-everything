//! `dsl-app-window`: has the windows of one app of a distribution on a Windows or Mac desktop.
//!
//! `dsl-app-window --state <folder> --package <app>`. The window manager (`dsl-wm`) starts it
//! with the app's first window, and it ends with the last.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(any(windows, target_os = "macos"))]
fn main() -> ExitCode {
    use dsl_host_core::windows::{app_window, program};
    program::run("dsl-app-window", false, |state, arguments| {
        app_window::run(state, program::app(arguments)?, arguments)
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() -> ExitCode {
    eprintln!("dsl-app-window: this host's own service shows the windows");
    ExitCode::FAILURE
}
