//! `dsw`: DSW's command, for the apps of its guest.
//!
//! ```text
//! dsw list [--json]        the installed apps, their programs and what they may use
//! dsw install <installer> [with-folder] [network] [camera] [microphone] [usb]
//!                          runs an installer, or a program that needs no installation, in the
//!                          guest, and says what the app is called from then on;
//!                          with-folder lets it read the folder it is in, for one that needs
//!                          the files beside it; it ends when the app is installed, and the
//!                          app may go on
//! dsw run <id> [<program>] runs a program of an app, and ends with what it ended with; without
//!                          a name the only one the app has
//! dsw permit <id> network|camera|microphone|usb on|off
//!                          allows the app something or refuses it, from its next start on
//! dsw permit <id> <folder> read|write|off
//!                          opens a folder to the app or closes it, from its next start on
//! dsw remove <id>          ends an app and removes it
//! dsw open <program> [<argument>]...
//!                          opens a program of the guest's own system, such as `notepad`, in a window here, and ends
//!                          with what it ended with. The guest is started for it where none runs
//! dsw account [<name>]     says what the account of the guest's apps is called, or calls it that
//!                          from the guest's next start on
//! dsw stop                 ends the guest, as when its user turns a computer off
//! dsw system               says which files the guest's system is started from, and why
//! dsw system ready [behind]
//!                          makes ahead what the guest's first start would wait for, where its system is this
//!                          computer's own: for whoever installs DSW, and after an update of Windows. With
//!                          `behind` all other programs come first
//! dsw system get           says why an image of it is needed and how large that is, and opens the page
//!                          of its maker that gives it
//! dsw system use <image> [<edition>]
//!                          sees that the image is the maker's, and has the guest started from it where
//!                          this computer's own files cannot be used; Professional without an edition
//! ```

use std::process::ExitCode;

#[path = "../system.rs"]
mod system;

/// The words behind `system`, when that is what is asked for.
fn of_system(arguments: &[String]) -> Option<&[String]> {
    let (first, rest) = arguments.split_first()?;
    (first == "system").then_some(rest)
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(words) = of_system(&arguments) {
        return system::command(words);
    }
    eprintln!("dsw: the apps are shown by the desktop of Windows alone so far");
    ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(words) = of_system(&arguments) {
        return system::command(words);
    }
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
    use dsw_host::installing::{self, Answer};
    use dsw_host::running;

    match words {
        ["open", program, arguments @ ..] => {
            let code = running::open(program, arguments)?;
            // The whole number, which is more than an `ExitCode` holds.
            std::process::exit(code as i32)
        }
        ["account"] => {
            match dsw_link::account::chosen()? {
                Some(name) => println!("{name}"),
                None => println!("it has no name yet: `dsw account <name>` gives it one"),
            }
            return Ok(ExitCode::SUCCESS);
        }
        ["account", name] => {
            dsw_link::account::choose(name)?;
            return Ok(ExitCode::SUCCESS);
        }
        ["stop"] => {
            running::stop()?;
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }

    let sandbox = dsw_host::host::of_this_user()?;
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
                for one in dsx_base::allowed::Use::ALL {
                    if app.permissions.grants.has(one) {
                        println!("    uses {}", one.name());
                    }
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
            match installing::ask(&sandbox.host.programs, file, allowed)? {
                Answer::Installed(id) => println!("installed {id}"),
                Answer::Failed(why) => return Err(why),
            }
        }
        ["run", id, rest @ ..] if rest.len() < 2 => {
            let code = sandbox.run(id, rest.first().copied())?;
            // The whole number, which is more than an `ExitCode` holds.
            std::process::exit(code as i32)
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
    dsw permit <id> <folder> read|write|off | dsw remove <id> | \
    dsw open <program> [<argument>]... | dsw account [<name>] | dsw stop | \
    dsw system [get | use <image> [<edition>]]";
