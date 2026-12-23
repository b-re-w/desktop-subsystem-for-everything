//! `dsl-open`: what an entry of the host's start menu runs. It has DSL's service open the app in
//! its distribution, and starts the service first when it does not run.
//!
//! `dsl-open [--state <folder>] [--action <id>] <distribution> <app> [<file or link>]...`
//!
//! Everything after the app is a file or a link, whatever it looks like: they come from other
//! programs. In a macOS bundle it takes no arguments: the bundle says which app it opens, and
//! the files come from the Finder.

// A program that opens a window shows no console of its own.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

use dsl_host_core::integration::opener::{self, Asked};

#[cfg(target_os = "macos")]
#[path = "../../../platform/macos/integration/bundle.rs"]
mod bundle;

fn main() -> ExitCode {
    #[cfg(target_os = "macos")]
    if std::env::args_os().len() == 1 {
        if let Some(asked) = bundle::asked() {
            bundle::run(asked);
        }
    }
    let done = Asked::parse(std::env::args_os().skip(1)).and_then(|asked| opener::open(&asked));
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            opener::tell(&why);
            ExitCode::FAILURE
        }
    }
}
