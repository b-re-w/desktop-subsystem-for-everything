//! `dsl`: DSL's command.
//!
//! ```text
//! dsl list                 the installed distributions, and the ones that can be added
//! dsl install <id>         adds a distribution
//! dsl remove <id>          removes a distribution and its disks, the default one too
//! dsl start                runs DSL until this command's input ends (dsl-hostd)
//! dsl shell                opens a shell in a distribution, starting DSL when it does not run
//! dsl shell -- <command> [<argument>...]
//!                          has the shell there run one command, and ends with its exit code
//! ```
//!
//! `dsl --state <folder> ...` uses another folder than the user's own for DSL's state, for tests.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use dsl_host_core::distros::{self, Installed, Processor};
use dsl_host_core::{blank_disk, command_line, layout, places, starting, wsl};
use dsx_process::shell_client;
use dsx_process::terminal::NOT_STARTED;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (named, words) = match words.as_slice() {
        ["--state", folder, rest @ ..] => (Some(PathBuf::from(folder)), rest),
        words => (None, words),
    };
    let result = match (named.clone().or_else(places::state), words) {
        (None, _) => Err("this user has no folder for DSL's state".to_owned()),
        (Some(state), ["list"]) => list(&state),
        (Some(state), ["install", id]) => install(&state, id),
        (Some(state), ["remove", id]) => remove(&state, id),
        (Some(_), ["start"]) => start(named.as_deref()),
        (Some(state), ["shell"]) => return shell(&state, Vec::new()),
        (Some(state), ["shell", "--", command @ ..]) if !command.is_empty() => {
            return shell(&state, vec![command_line::line(command)])
        }
        _ => Err(
            "usage: dsl list | dsl install <id> | dsl remove <id> | dsl start | \
             dsl shell [-- <command>]"
                .to_owned(),
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dsl: {error}");
            ExitCode::FAILURE
        }
    }
}

fn read_installed(state: &Path) -> Installed {
    Installed::parse(&std::fs::read_to_string(layout::installed(state)).unwrap_or_default())
}

fn write_installed(state: &Path, installed: &Installed) -> Result<(), String> {
    let path = layout::installed(state);
    if !wsl::may_write(&path) {
        return Err(format!("{} is a place of WSL's", path.display()));
    }
    std::fs::create_dir_all(state).map_err(|e| format!("{}: {e}", state.display()))?;
    let fresh = path.with_extension("new");
    std::fs::write(&fresh, installed.to_text()).map_err(|e| format!("{}: {e}", fresh.display()))?;
    std::fs::rename(&fresh, &path).map_err(|e| format!("{}: {e}", path.display()))
}

fn list(state: &Path) -> Result<(), String> {
    let installed = read_installed(state);
    for offered in distros::offered_on(Processor::host()) {
        let mark = if installed.contains(offered.id) {
            "*"
        } else {
            " "
        };
        let note = if offered.recommended {
            " (recommended)"
        } else {
            ""
        };
        println!("{mark} {:<16} {}{note}", offered.id, offered.name);
    }
    Ok(())
}

fn install(state: &Path, id: &str) -> Result<(), String> {
    let mut installed = read_installed(state);
    installed
        .add(id, Processor::host())
        .map_err(|e| e.to_string())?;
    let system = layout::system_disk(state, id);
    if !system.exists() {
        return Err(format!(
            "{} is not there yet; its pinned image makes it",
            system.display()
        ));
    }
    let data = layout::data(state, id);
    std::fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    let disk = layout::data_disk(state, id);
    blank_disk::make(&disk, blank_disk::LARGEST).map_err(|e| format!("{}: {e}", disk.display()))?;
    write_installed(state, &installed)
}

fn remove(state: &Path, id: &str) -> Result<(), String> {
    let mut installed = read_installed(state);
    installed.remove(id).map_err(|e| e.to_string())?;
    // First it is no longer installed, so it never starts from a folder that is half removed.
    write_installed(state, &installed)?;
    let folder = layout::distribution(state, id);
    match std::fs::remove_dir_all(&folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", folder.display()))
        }
        _ => Ok(()),
    }
}

/// Opens a shell in the terminal this program is in, and ends as the shell does.
fn shell(state: &Path, command: Vec<String>) -> ExitCode {
    let spec = shell_client::here(command);
    let ended = starting::ensure(state, None)
        .and_then(|service| service.shell(&spec))
        .and_then(|connection| shell_client::run(connection, spec.pty));
    let code = ended.unwrap_or_else(|error| {
        eprintln!("dsl: {error}");
        NOT_STARTED
    });
    ExitCode::from(code as u8)
}

fn start(state: Option<&Path>) -> Result<(), String> {
    let here = std::env::current_exe().map_err(|e| format!("where this program is: {e}"))?;
    let service = here.with_file_name(format!("dsl-hostd{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(&service);
    if let Some(state) = state {
        command.arg("--state").arg(state);
    }
    let status = command
        .status()
        .map_err(|e| format!("starting {}: {e}", service.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("dsl-hostd ended with {status}"))
    }
}
