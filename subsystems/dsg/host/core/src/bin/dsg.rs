//! `dsg`: a shell of DSG's guest in this terminal.
//!
//! ```text
//! dsg                       opens a shell, starting DSG when it does not run
//! dsg -- <command> [<argument>...]
//!                           runs one command there, and ends with its exit code
//! dsg --version
//! ```
//!
//! The first shell in a terminal asks for the name and the password of the guest's user, and every shell and
//! command after that is that user's. A command before that is root's.
//!
//! DSG runs for as long as a shell is open.

use std::process::ExitCode;

use dsg_host_core::{first_user, places, starting};
use dsx_process::shell_client;
use dsx_process::terminal::{fragment_json, profile, NOT_STARTED};

const USAGE: &str = "usage: dsg [-- <command> [<argument>...]] | dsg --version";

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let command = match words.split_first() {
        None => Vec::new(),
        Some((first, [])) if first == "--version" => {
            // The release this program belongs to, which the installer's build sets.
            let version = option_env!("DSG_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
            println!("dsg {version}");
            return ExitCode::SUCCESS;
        }
        // For the installer, which puts it where the host's terminal program reads it.
        Some((first, [])) if first == "--terminal-profile" => {
            print!("{}", profiles());
            return ExitCode::SUCCESS;
        }
        Some((first, [])) if first == "--help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some((first, command)) if first == "--" && !command.is_empty() => command.to_vec(),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let code = shell(command).unwrap_or_else(|why| {
        eprintln!("dsg: {why}");
        NOT_STARTED
    });
    // A host's exit code has room for the guest's, and 1 stands for any other.
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// DSG in the list of Windows Terminal, as its setup installs it.
fn profiles() -> String {
    let command = vec![r"%ProgramFiles%\DSG\dsg.exe".to_owned()];
    let icon = r"%ProgramFiles%\DSG\dsg.png";
    fragment_json(&[profile("DSG", "", command, icon, "%USERPROFILE%")])
}

fn shell(command: Vec<String>) -> Result<i32, String> {
    let state = places::state().ok_or("this user has no folder for DSG's state")?;
    let own = std::env::current_exe().map_err(|why| format!("dsg cannot find itself: {why}"))?;
    // The command in a folder of the path may be a link to the one beside the other programs.
    let own = own.canonicalize().unwrap_or(own);
    let programs = own.parent().ok_or("dsg is in no folder")?;
    let spec = shell_client::here(command);
    let _stays = if spec.command.is_empty() && spec.pty {
        first_user::set_up(&state, programs)?
    } else {
        if std::env::var_os(first_user::ASKS).is_none() {
            first_user::wait(&state)?;
        }
        None
    };
    let connection = starting::shell(&state, programs, &spec)?;
    shell_client::run(connection, spec.pty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g_fr1_the_terminals_list_has_dsg_with_its_command_in_quotes() {
        let text = profiles();
        assert!(text.contains(r#""name": "DSG""#), "{text}");
        // The folder that the variable stands for has a space in its name.
        let command = r#""commandline": "\"%ProgramFiles%\\DSG\\dsg.exe\"""#;
        assert!(text.contains(command), "{text}");
    }
}
