//! `dsl`: DSL's command.
//!
//! ```text
//! dsl list                 the installed distributions, and the ones that can be added
//! dsl install [<id>]       adds a distribution, or the default one
//! dsl install --image <file> <id>
//!                          adds it from its publisher's image, which was downloaded already
//! dsl remove <id>          removes a distribution and its disks, the default one too
//! dsl start                runs DSL until this command's input ends (dsl-hostd)
//! dsl share <id>           the host's folders and drives a distribution sees
//! dsl share <id> <what> on|off
//!                          turns one on or off: `drives`, a standard folder (`Documents`), or
//!                          the whole path of a folder; from DSL's next start on
//! ```
//!
//! `dsl --state <folder> ...` uses another folder than the user's own for DSL's state, for tests.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use dsl_host_core::distros::{self, Processor};
use dsl_host_core::integration::shares::{Chosen, ALL_DRIVES};
use dsl_host_core::{install, integration, layout, places};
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
        (Some(state), ["install"]) => default_id().and_then(|id| add(&state, id, None)),
        (Some(state), ["install", id]) => add(&state, id, None),
        (Some(state), ["install", "--image", image, id]) => add(&state, id, Some(Path::new(image))),
        (Some(state), ["remove", id]) => install::remove(&state, id),
        (Some(_), ["start"]) => start(named.as_deref()),
        (Some(state), ["share", id]) => shared(&state, id),
        (Some(state), ["share", id, what, "on"]) => share(&state, id, what, true),
        (Some(state), ["share", id, what, "off"]) => share(&state, id, what, false),
        _ => Err(
            "usage: dsl list | dsl install [--image <file>] [<id>] | dsl remove <id> | dsl start | \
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

fn list(state: &Path) -> Result<(), String> {
    let installed = install::read_installed(state);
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

/// The distribution a new install has.
fn default_id() -> Result<&'static str, String> {
    distros::offered_on(Processor::host())
        .into_iter()
        .find(|offered| offered.default)
        .map(|offered| offered.id)
        .ok_or_else(|| "DSL has no distribution for this computer".to_owned())
}

fn add(state: &Path, id: &str, image: Option<&Path>) -> Result<(), String> {
    let pin = distros::offered_pin(id, Processor::host()).map_err(|why| why.to_string())?;
    install::install(state, &pin, image, &mut install::Computer)
}

fn check_installed(state: &Path, id: &str) -> Result<(), String> {
    if install::read_installed(state).contains(id) {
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
