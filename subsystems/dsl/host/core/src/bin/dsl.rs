//! `dsl`: DSL's command.
//!
//! ```text
//! dsl list                 the installed distributions, and the ones that can be added
//! dsl install <id>         adds a distribution
//! dsl remove <id>          removes a distribution and its disks, the default one too
//! dsl start                runs DSL until this command's input ends (dsl-hostd)
//! dsl share <id>           the host's folders and drives a distribution sees
//! dsl share <id> <what> on|off
//!                          turns one on or off: `drives`, a standard folder (`Documents`), or
//!                          the whole path of a folder; at once when DSL runs. What a program has
//!                          open in a folder that is turned off gives it an error from then on
//! ```
//!
//! `dsl --state <folder> ...` uses another folder than the user's own for DSL's state, for tests.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use dsl_host_core::distros::{self, Installed, Processor};
use dsl_host_core::integration::shares::{Chosen, ALL_DRIVES};
use dsl_host_core::integration::{self, menu, opener};
use dsl_host_core::{blank_disk, layout, places, wsl};
use dsx_files::file_share::FOLDERS;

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
        (Some(state), ["share", id]) => shared(&state, id),
        (Some(state), ["share", id, what, "on"]) => share(&state, id, what, true),
        (Some(state), ["share", id, what, "off"]) => share(&state, id, what, false),
        _ => Err(
            "usage: dsl list | dsl install <id> | dsl remove <id> | dsl start | \
                  dsl share <id> [<folder>|drives on|off]"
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
            return Err(format!("{}: {e}", folder.display()));
        }
        _ => {}
    }
    menu::clear(state, installed.ids())
}

fn check_installed(state: &Path, id: &str) -> Result<(), String> {
    if read_installed(state).contains(id) {
        Ok(())
    } else {
        Err(format!("{id} is not installed"))
    }
}

fn shared(state: &Path, id: &str) -> Result<(), String> {
    check_installed(state, id)?;
    let chosen = Chosen::read(state, id);
    for name in std::iter::once(ALL_DRIVES).chain(FOLDERS) {
        let on = chosen.is_on(name, integration::is_sandbox());
        println!("{} {name}", if on { "on " } else { "off" });
    }
    for folder in &chosen.folders {
        println!("on  {}", folder.display());
    }
    Ok(())
}

fn share(state: &Path, id: &str, what: &str, on: bool) -> Result<(), String> {
    check_installed(state, id)?;
    if opener::share(state, id, what, on)? {
        return Ok(());
    }
    // DSL does not run: it starts with what is chosen here.
    let mut chosen = Chosen::read(state, id);
    chosen.set(what, on)?;
    chosen
        .write(state, id)
        .map_err(|e| format!("{}: {e}", layout::settings(state, id).display()))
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
