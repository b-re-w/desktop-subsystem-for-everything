//! `dsl`: DSL's command.
//!
//! ```text
//! dsl list                 the installed distributions, and the ones that can be added
//! dsl install <id>         adds a distribution
//! dsl remove <id>          removes a distribution and its disk, the default one too
//! dsl start                runs DSL until this command's input ends (dsl-hostd)
//! ```

use std::path::Path;
use std::process::{Command, ExitCode};

use dsl_host_core::distros::{self, Installed, Processor};
use dsl_host_core::{layout, places, wsl};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        ["list"] => list(),
        ["install", id] => change(id, true),
        ["remove", id] => change(id, false),
        ["start"] => start(),
        _ => Err("usage: dsl list | dsl install <id> | dsl remove <id> | dsl start".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dsl: {error}");
            ExitCode::FAILURE
        }
    }
}

fn state() -> Result<std::path::PathBuf, String> {
    places::state().ok_or_else(|| "this user has no folder for DSL's state".to_owned())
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

fn list() -> Result<(), String> {
    let installed = read_installed(&state()?);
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

fn change(id: &str, add: bool) -> Result<(), String> {
    let state = state()?;
    let mut installed = read_installed(&state);
    if add {
        installed
            .add(id, Processor::host())
            .map_err(|e| e.to_string())?;
        let disk = layout::disk(&state, id);
        if !disk.exists() {
            return Err(format!(
                "{} is not there yet; its pinned image makes it",
                disk.display()
            ));
        }
    } else {
        installed.remove(id).map_err(|e| e.to_string())?;
        let folder = layout::distribution(&state, id);
        match std::fs::remove_dir_all(&folder) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{}: {e}", folder.display()))
            }
            _ => {}
        }
    }
    write_installed(&state, &installed)
}

fn start() -> Result<(), String> {
    let here = std::env::current_exe().map_err(|e| format!("where this program is: {e}"))?;
    let service = here.with_file_name(format!("dsl-hostd{}", std::env::consts::EXE_SUFFIX));
    let status = Command::new(&service)
        .status()
        .map_err(|e| format!("starting {}: {e}", service.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("dsl-hostd ended with {status}"))
    }
}
