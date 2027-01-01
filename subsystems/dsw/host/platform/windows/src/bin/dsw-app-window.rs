//! `dsw-app-window`: has the windows of one app of the guest on a Windows desktop.
//!
//! `dsw-app-window --place <place> --package <app>`. The window manager (`dsw-wm`) starts it with the app's first window,
//! and it ends with the last.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    use dsw_host::windows::{app_window, model::GUEST, names::PLACE_ARGUMENT};
    use dsx_window::compositor::window_hosts::{argument, package_argument};
    let words: Vec<String> = std::env::args().skip(1).collect();
    let app = package_argument(&GUEST.apps, &words).flatten();
    let Some((place, app)) = argument(&words, PLACE_ARGUMENT).zip(app) else {
        return ExitCode::from(2);
    };
    dsw_host::ends(app_window::run(&place, app))
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("dsw-app-window: the apps are shown by the desktop of Windows alone so far");
    ExitCode::FAILURE
}
