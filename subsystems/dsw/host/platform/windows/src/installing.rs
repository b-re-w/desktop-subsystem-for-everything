//! Installing an app in a program of its own, `dsw-open`, so that the command that asked for it
//! ends when the app is installed though programs its installer started go on. They end with the
//! program that runs them, which stays for as long as they do.
//!
//! The command hears of the app in one line at the other's standard output.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::process::{Command, Stdio};

use dsw_host_core::app::Permissions;
use dsw_host_core::sandbox::{Outcome, Sandbox, With};
use serde_json::{json, Value};
use windows_sys::Win32::System::Console::{
    AttachConsole, FreeConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS,
    STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};

use crate::host::Windows;

/// The program that starts what the user opens and shows no console of its own.
pub const OPENER: &str = "dsw-open.exe";

/// What came of it, for the command that asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The app is installed, and is called this from now on.
    Installed(String),
    /// It cannot run in the sandbox, and the user was told and chose whether to open it in DSW.
    CannotRun { open_in_dsw: bool },
    /// Why it is not installed.
    Failed(String),
}

impl Answer {
    fn text(&self) -> String {
        match self {
            Answer::Installed(id) => json!({ "installed": id }),
            Answer::CannotRun { open_in_dsw } => json!({ "open_in_dsw": open_in_dsw }),
            Answer::Failed(why) => json!({ "failed": why }),
        }
        .to_string()
    }

    fn read(text: &str) -> Option<Answer> {
        let value: Value = serde_json::from_str(text).ok()?;
        let word = |name: &str| Some(value.get(name)?.as_str()?.to_owned());
        word("installed")
            .map(Answer::Installed)
            .or_else(|| word("failed").map(Answer::Failed))
            .or_else(|| {
                let open_in_dsw = value.get("open_in_dsw")?.as_bool()?;
                Some(Answer::CannotRun { open_in_dsw })
            })
    }
}

/// Has the installer `file` run as `allowed` says, and returns when its app is installed or cannot
/// be.
pub fn ask(programs: &Path, file: &str, allowed: &[&str]) -> Result<Answer, String> {
    // A mistake in the words is told before anything starts.
    read_allowed(allowed)?;
    let opener = programs.join(OPENER);
    let failed = |why| format!("starting {}: {why}", opener.display());
    let mut working = Command::new(&opener)
        .arg("install")
        .arg(file)
        .args(allowed)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut line = String::new();
    if let Some(said) = working.stdout.take() {
        BufReader::new(said).read_line(&mut line).map_err(failed)?;
    }
    if let Some(answer) = Answer::read(&line) {
        return Ok(answer);
    }
    let ended = working.wait().map_err(failed)?;
    Err(format!(
        "{} ended before it was done: {ended}",
        opener.display()
    ))
}

/// What the words after an installer allow it.
fn read_allowed(words: &[&str]) -> Result<(With, Permissions), String> {
    let (mut with, mut permissions) = (With::Nothing, Permissions::default());
    for word in words {
        if *word == "with-folder" {
            with = With::ItsFolder;
        } else if !permissions.set(word, true) {
            return Err(format!("{word} is nothing an app can be allowed"));
        }
    }
    Ok((with, permissions))
}

/// The command, which waits for one answer.
struct Asking(Option<File>);

impl Asking {
    /// Takes this program's output for the answer. What an installer writes goes to the output for
    /// mistakes instead, at the terminal the command was typed in.
    fn new() -> Asking {
        // SAFETY: the handle was made for this program, which has it here alone from now on.
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
            let output = GetStdHandle(STD_OUTPUT_HANDLE);
            SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE));
            let is_one = !output.is_null() && output as isize != -1;
            Asking(is_one.then(|| File::from_raw_handle(output)))
        }
    }

    /// Answers, once. The terminal is let go: closing it would close the app.
    fn answer(&mut self, answer: &Answer) {
        if let Some(mut output) = self.0.take() {
            // A command that was ended meanwhile hears nothing.
            let _ = writeln!(output, "{}", answer.text());
            // SAFETY: the call takes nothing.
            unsafe { FreeConsole() };
        }
    }
}

/// Installs for a command that asks, and returns when the last program of the installer is gone.
pub fn serve(sandbox: &Sandbox<Windows>, file: &str, allowed: &[&str]) -> Result<(), String> {
    let mut asking = Asking::new();
    let mut install = || {
        let (with, permissions) = read_allowed(allowed)?;
        let file = std::path::absolute(file).map_err(|why| format!("finding {file}: {why}"))?;
        // The folder the command was typed in stays the user's to move or remove.
        let _ = std::env::set_current_dir(&sandbox.0.programs);
        sandbox.install(&file, with, permissions, |app| {
            asking.answer(&Answer::Installed(app.id.to_string()))
        })
    };
    let done = install();
    let was_told = asking.0.is_none();
    asking.answer(&match done {
        Ok(Outcome::Done(app)) => Answer::Installed(app.id.to_string()),
        Ok(Outcome::CannotRun { open_in_dsw, .. }) => Answer::CannotRun { open_in_dsw },
        // Nobody waits for this one any more.
        Err(why) if was_told => return Err(why),
        Err(why) => Answer::Failed(why),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_the_command_reads_what_came_of_an_installation() {
        for answer in [
            Answer::Installed("app".into()),
            Answer::CannotRun { open_in_dsw: true },
            Answer::Failed("two\nlines \"quoted\"".into()),
        ] {
            assert!(!answer.text().contains('\n'));
            assert_eq!(Answer::read(&answer.text()), Some(answer));
        }
        assert_eq!(Answer::read(""), None);
    }

    #[test]
    fn w_fr11_an_installer_is_allowed_only_what_was_said() {
        let (with, allowed) = read_allowed(&["with-folder", "network"]).unwrap();
        assert_eq!(with, With::ItsFolder);
        let mut expected = Permissions::default();
        expected.set("network", true);
        assert_eq!(allowed, expected);
        assert!(read_allowed(&["everything"]).is_err());
    }
}
