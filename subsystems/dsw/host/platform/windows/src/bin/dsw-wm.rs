//! `dsw-wm`: shows the windows of the guest's apps on a Windows desktop.
//!
//! `dsw-wm --place <place> --kernel <process>`. The kernel's process starts it with the guest's first window, and it ends
//! with the last. What it says goes to `windows.log` of DSW's folder.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    use dsw_host::windows::{manager, names::PLACE_ARGUMENT};
    use dsx_window::compositor::window_hosts::argument;
    let words: Vec<String> = std::env::args().skip(1).collect();
    let kernel = argument(&words, "--kernel").and_then(|kernel| kernel.parse().ok());
    let Some((place, kernel)) = argument(&words, PLACE_ARGUMENT).zip(kernel) else {
        return ExitCode::from(2);
    };
    dsw_host::ends(manager::run(&place, kernel))
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("dsw-wm: the apps are shown by the desktop of Windows alone so far");
    ExitCode::FAILURE
}
