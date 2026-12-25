//! `dsw`: DSW's command, for now for its sandbox.
//!
//! ```text
//! dsw list [--json]        the installed apps, their programs and what they may use
//! dsw install <installer> [with-folder] [network] [camera] [microphone] [usb]
//!                          runs an installer, or a program that needs no installation, in a
//!                          sandbox of its own, and says what the app is called from then on;
//!                          with-folder lets it read the folder it is in, for one that needs
//!                          the files beside it
//! dsw run <id> [<program>] runs a program of an app, and ends with what it ended with; without
//!                          a name the only one the app has
//! dsw permit <id> network|camera|microphone|usb on|off
//!                          allows the app something or refuses it, from its next start on
//! dsw permit <id> <folder> read|write|off
//!                          opens a folder to the app or closes it, from its next start on
//! dsw remove <id>          ends an app and removes it with everything it wrote
//! ```
//!
//! An app that cannot run in the sandbox, since it installs a driver or cannot do without a
//! service, ends the command with [`CANNOT_RUN`] after its notice.

#[cfg(windows)]
use std::path::Path;
use std::process::ExitCode;

/// What the command ends with for an app that cannot run in the sandbox.
#[cfg(windows)]
const CANNOT_RUN: u8 = 3;

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("dsw: the sandbox shares the host's kernel, and this host has another one");
    ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match command(&words) {
        Ok(code) => code,
        Err(why) => {
            eprintln!("dsw: {why}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn command(words: &[&str]) -> Result<ExitCode, String> {
    use dsw_host::host::Windows;
    use dsw_host_core::app::Permissions;
    use dsw_host_core::sandbox::{Outcome, Sandbox, With};

    let sandbox = Sandbox(Windows::of_this_user()?);
    match words {
        ["list"] => {
            for app in sandbox.list()? {
                println!(
                    "{}  {}",
                    app.id,
                    dsx_base::sandbox::app_name(&app.name, true)
                );
                for program in &app.programs {
                    println!("    {}  {}", program.name, program.path);
                }
                for (folder, writes) in &app.permissions.folders {
                    println!("    {} {folder}", if *writes { "writes" } else { "reads" });
                }
            }
        }
        ["list", "--json"] => {
            for app in sandbox.list()? {
                println!("{}", app.json());
            }
        }
        ["install", file, allowed @ ..] => {
            let mut permissions = Permissions::default();
            let mut with = With::Nothing;
            for name in allowed {
                if *name == "with-folder" {
                    with = With::ItsFolder;
                } else if !permissions.set(name, true) {
                    return Err(format!("{name} is nothing an app can be allowed; {USAGE}"));
                }
            }
            match sandbox.install(Path::new(file), with, permissions)? {
                Outcome::Done(app) => println!("installed {}", app.id),
                Outcome::CannotRun { open_in_dsw, .. } => return cannot_run(open_in_dsw),
            }
        }
        ["run", id, rest @ ..] if rest.len() < 2 => {
            return match sandbox.run(id, rest.first().copied())? {
                // The whole number, which is more than an `ExitCode` holds.
                Outcome::Done(code) => std::process::exit(code as i32),
                Outcome::CannotRun { open_in_dsw, .. } => cannot_run(open_in_dsw),
            };
        }
        ["permit", id, what, "off"] => sandbox.permit(id, |may, _| {
            if may.set(what, false) || may.close(what) {
                Ok(())
            } else {
                Err(format!("{what} is not open to {id}"))
            }
        })?,
        ["permit", id, what, "on"] => sandbox.permit(id, |may, _| {
            if may.set(what, true) {
                Ok(())
            } else {
                Err(format!("a folder is opened with `read` or `write`: {what}"))
            }
        })?,
        ["permit", id, folder, how @ ("read" | "write")] => {
            sandbox.permit(id, |may, kept| may.open(folder, *how == "write", kept))?
        }
        ["remove", id] => sandbox.remove(id)?,
        _ => return Err(USAGE.to_owned()),
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(windows)]
const USAGE: &str = "usage: dsw list [--json] | \
    dsw install <installer> [with-folder] [network] [camera] [microphone] [usb] | dsw run <id> [<program>] | \
    dsw permit <id> network|camera|microphone|usb on|off | \
    dsw permit <id> <folder> read|write|off | dsw remove <id>";

#[cfg(windows)]
fn cannot_run(open_in_dsw: bool) -> Result<ExitCode, String> {
    if open_in_dsw {
        return Err(
            "the part of DSW that runs apps on a kernel of its own is not in this build yet"
                .to_owned(),
        );
    }
    Ok(ExitCode::from(CANNOT_RUN))
}
