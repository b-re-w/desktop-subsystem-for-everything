//! What the two programs of the windows have in common: their arguments and their log.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use dsx_window::compositor::window_hosts::{argument, package_argument, PACKAGE_ARGUMENT};

use super::names::STATE_ARGUMENT;
use super::tasks::GUEST;
use crate::layout;
use crate::log::{self, UntilWritten};

/// The value of the argument `name`.
pub fn value(arguments: &[String], name: &str) -> Result<String, String> {
    argument(arguments, name).ok_or_else(|| format!("{name} is missing"))
}

/// The app the arguments name.
pub fn app(arguments: &[String]) -> Result<String, String> {
    (package_argument(&GUEST.apps, arguments).flatten())
        .ok_or_else(|| format!("{PACKAGE_ARGUMENT} names no app of a distribution"))
}

/// Has what this program says go to the log of the windows. The first program of them begins it
/// anew, and has what it said in it once what this gives is dropped; each other adds to its end.
fn say_in_log(state: &Path, begins: bool) -> std::io::Result<Option<UntilWritten>> {
    let path = layout::windows_log(state);
    if begins {
        log::say_to(&path).map(Some)
    } else {
        log::say_beside(&path).map(|()| None)
    }
}

/// Runs the program `name`: `work` is given the state's folder and every argument.
pub fn run(
    name: &str,
    begins_log: bool,
    work: impl FnOnce(&Path, &[String]) -> Result<(), String>,
) -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // Until why it failed is said too.
    let mut written = None;
    let done = value(&arguments, STATE_ARGUMENT).and_then(|state| {
        let state = PathBuf::from(state);
        written = say_in_log(&state, begins_log).map_err(|why| why.to_string())?;
        work(&state, &arguments)
    });
    let code = match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{name}: {why}");
            ExitCode::FAILURE
        }
    };
    drop(written);
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr4_only_an_app_of_a_distribution_has_windows() {
        let named = |name: &str| app(&[PACKAGE_ARGUMENT.to_owned(), name.to_owned()]);
        let known = dsl_integration_protocol::desktop_id("ubuntu", "org.gnome.TextEditor");
        assert_eq!(named(&known), Ok(known.clone()));
        assert!(named(r"..\..\other").is_err());
        assert!(app(&[]).is_err());
    }
}
