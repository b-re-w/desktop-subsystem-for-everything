//! One run of `dsl features tidy` that the host's own scheduler makes, on the day on which something goes that
//! nobody uses. DSL need not run for that, nor the user open anything.
//!
//! Nothing is asked of the host as long as there is nothing that could go. When the day comes and what was to go
//! was used meanwhile, that run asks for the next one, so the host is not told of each use.

use std::io;
use std::path::{Path, PathBuf};

use dsx_files::feature_book::Day;
use dsx_files::file_write::replace;
use sha2::{Digest, Sha256};

use crate::{layout, places};

#[cfg_attr(windows, path = "maintenance.mingw.rs")]
#[cfg_attr(target_os = "linux", path = "maintenance.linux.rs")]
#[cfg_attr(target_os = "macos", path = "maintenance.macos.rs")]
mod host;

/// What the host is asked to run, and on which day.
pub(crate) struct Run {
    pub name: String,
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub day: Day,
}

/// The name of the task: the user has one, and each state of a test's another.
fn name(state: &Path) -> String {
    match places::state().as_deref() == Some(state) {
        true => host::name(),
        false => {
            let sum = Sha256::digest(state.to_string_lossy().as_bytes());
            let sum: String = sum[..4].iter().map(|byte| format!("{byte:02x}")).collect();
            format!("{}-{sum}", host::name())
        }
    }
}

/// The day that the host was asked for.
fn asked(state: &Path) -> Option<Day> {
    let text = std::fs::read_to_string(layout::maintenance(state)).ok()?;
    text.trim().parse().ok()
}

/// Has the host run it on `next`, unless it does on an earlier day already, or never without one.
pub(crate) fn follow(state: &Path, next: Option<Day>) -> Result<(), String> {
    let path = layout::maintenance(state);
    let at = |why: io::Error| format!("{}: {why}", path.display());
    match (asked(state), next) {
        (None, None) => Ok(()),
        (Some(asked), Some(next)) if asked <= next => Ok(()),
        (_, Some(day)) => {
            let own = std::env::current_exe().map_err(|why| why.to_string())?;
            let folder = own.parent().ok_or("this program is in no folder")?;
            let program = format!("{}{}", host::PROGRAM, std::env::consts::EXE_SUFFIX);
            let state_word = state.to_str().ok_or("the folder of the state is no text")?;
            host::ask(&Run {
                name: name(state),
                program: folder.join(program),
                arguments: host::words(state_word),
                day,
            })?;
            replace(&path, day.to_string().as_bytes(), "new").map_err(at)
        }
        (Some(_), None) => clear(state),
    }
}

/// The run that was asked for is over: the host has none of DSL's now.
pub(crate) fn ran(state: &Path) -> Result<(), String> {
    match asked(state) {
        Some(_) => clear(state),
        None => Ok(()),
    }
}

/// Has the host forget it.
pub(crate) fn clear(state: &Path) -> Result<(), String> {
    host::forget(&name(state))?;
    match std::fs::remove_file(layout::maintenance(state)) {
        Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why.to_string()),
        _ => Ok(()),
    }
}
