//! `dsw-open`: runs what DSW starts without a terminal, and shows no console of its own.
//!
//! ```text
//! dsw-open install <installer> [<word>]...  what `dsw install` asks for, which it ends before
//! dsw-open run <id> <program>               what an entry of the start menu starts
//! dsw-open remove <id>                      what the list of installed apps removes an app with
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
        // The whole number, which is more than an `ExitCode` holds.
        Ok(code) => std::process::exit(code as i32),
        Err(why) => {
            dsw_host::notice::tell(&why);
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn command(words: &[&str]) -> Result<u32, String> {
    use dsw_host::host::Windows;
    use dsw_host::installing;
    use dsw_host::notice::cannot_run;
    use dsw_host_core::sandbox::{Outcome, Sandbox};

    let sandbox = Sandbox(Windows::of_this_user()?);
    match words {
        ["install", file, allowed @ ..] => installing::serve(&sandbox, file, allowed)?,
        ["run", id, program] => match sandbox.run(id, Some(program))? {
            Outcome::Done(code) => return Ok(code),
            Outcome::CannotRun { open_in_dsw, .. } => return cannot_run(open_in_dsw),
        },
        ["remove", id] => sandbox.remove(id)?,
        _ => return Err(USAGE.to_owned()),
    }
    Ok(0)
}

#[cfg(windows)]
const USAGE: &str =
    "usage: dsw-open install <installer> [<word>]... | dsw-open run <id> <program> | \
    dsw-open remove <id>";
