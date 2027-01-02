//! The user of the guest, who is set up as a shell is opened in a terminal for the first time, as in DSL.
//! Until then what nobody can be asked for (a command) is root's, and whoever comes while the user is being
//! asked waits. The guest makes the user and has the password (`dsg-user`); the host only keeps that there
//! is one.

use std::path::Path;

use dsx_process::new_user::{self, Asks, GIVEN_UP};
use dsx_process::shell_client::{ShellReply, ShellStream};
use dsx_process::terminal::ShellSpec;
use dsx_transport::Connection;

use crate::{places, starting};

const MAKES: &str = "/usr/libexec/dsg-user";
/// Ends with its input, which ends with the connection.
const STAYS: &str = "/bin/cat";

fn command(words: &[&str]) -> ShellSpec {
    ShellSpec {
        command: words.iter().map(|word| (*word).to_owned()).collect(),
        rows: 0,
        cols: 0,
        pty: false,
    }
}

/// Sleeps while somebody sets up the user in another window.
pub fn wait(state: &Path) -> Result<(), String> {
    if !places::has_user(state).exists() && state.exists() {
        new_user::hold(&places::asking(state), "dsg", "DSG")?;
    }
    Ok(())
}

/// Sets up the user in this terminal, unless there is one. An error when that was given up: the next
/// opening asks again. What this gives keeps the guest running until the shell is open.
pub fn set_up(state: &Path, programs: &Path) -> Result<Option<Box<dyn Connection>>, String> {
    let mark = places::has_user(state);
    if mark.exists() {
        return Ok(None);
    }
    places::make_folders(state).map_err(|why| format!("{}: {why}", state.display()))?;
    let _held = new_user::hold(&places::asking(state), "dsg", "DSG")?;
    // Another window may have set one up meanwhile.
    if mark.exists() {
        return Ok(None);
    }
    let stays = starting::shell(state, programs, &command(&[STAYS]))?;
    // The user's disk may be from another computer, and have one.
    if ends_with(starting::shell(
        state,
        programs,
        &command(&[MAKES, "--first"]),
    )?)? != 0
    {
        new_user::make("DSG", &mut Here)?
            .ok_or("DSG has no default user yet, so no shell opens; the next one asks again")?;
    }
    std::fs::write(&mark, "").map_err(|why| format!("{}: {why}", mark.display()))?;
    Ok(Some(stays))
}

/// The code that a command without a terminal ends with.
fn ends_with(connection: Box<dyn Connection>) -> Result<i32, String> {
    let mut stream = ShellStream::new(connection);
    loop {
        if let ShellReply::Exited { code, error } = stream.reply()? {
            return error.map_or(Ok(code), Err);
        }
    }
}

/// This terminal.
struct Here;

impl Asks for Here {
    /// In a program of its own, which reads the terminal alone and leaves it with its end: the shell that
    /// opens afterwards has every key.
    fn make(&mut self, user: &str) -> Result<i32, String> {
        let own = std::env::current_exe().map_err(|why| why.to_string())?;
        let done = std::process::Command::new(&own)
            .args(["--", MAKES, "--add", user])
            .env(ASKS, "1")
            .status()
            .map_err(|why| format!("{}: {why}", own.display()))?;
        Ok(done.code().unwrap_or(GIVEN_UP))
    }

    fn host_user(&self) -> String {
        new_user::host_name()
    }

    fn say(&mut self, line: &str) {
        println!("{line}");
    }

    fn ask(&mut self, question: &str) -> Result<Option<String>, String> {
        new_user::ask_here(question)
    }
}

/// Set for the program that makes the user, which does not wait until there is one.
pub const ASKS: &str = "DSG_MAKES_USER";
