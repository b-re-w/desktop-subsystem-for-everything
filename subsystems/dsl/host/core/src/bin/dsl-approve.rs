//! `dsl-approve`: the window in which the user says whether a program of a distribution gets root's rights, on
//! Windows. DSL's service starts it with the question on its input.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    dsl_host_core::approval::host::main()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("dsl-approve: this host's own desktop asks");
    ExitCode::FAILURE
}
