//! `dsw-open`: runs what DSW starts without a terminal, and shows no console of its own.
//!
//! ```text
//! dsw-open install <installer> [<word>]...  what `dsw install` asks for, which it ends before
//! ```

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(not(windows))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match command(&words) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            dsw_host::notice::tell(&why);
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn command(words: &[&str]) -> Result<(), String> {
    use dsw_host::host::Windows;
    use dsw_host::installing;
    use dsw_host_core::sandbox::Sandbox;

    let sandbox = Sandbox(Windows::of_this_user()?);
    match words {
        ["install", file, allowed @ ..] => installing::serve(&sandbox, file, allowed),
        _ => Err("usage: dsw-open install <installer> [<word>]...".to_owned()),
    }
}
