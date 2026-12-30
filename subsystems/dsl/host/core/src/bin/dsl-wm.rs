//! `dsl-wm`: shows the windows of the distributions' apps on a Windows or Mac desktop.
//!
//! `dsl-wm --state <folder> --from <place>`. DSL's service starts it when the first app of a
//! distribution shows something, hands it that distribution's connection at `<place>`, and it
//! ends with the last. What it says goes to `windows.log` of the state's folder.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(any(windows, target_os = "macos"))]
fn main() -> ExitCode {
    use dsl_host_core::windows::{desktop, names, program};
    program::run("dsl-wm", true, |state, arguments| {
        let from = program::value(arguments, names::FROM_ARGUMENT)?;
        desktop::run(state, &from, arguments)
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() -> ExitCode {
    eprintln!("dsl-wm: this host's own service shows the windows");
    ExitCode::FAILURE
}
