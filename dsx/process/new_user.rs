//! Asking for the first user of a guest in the terminal that opens it first. The words, the rules for the
//! name and who waits are the same for every guest; how the guest makes a user is its own, and so is
//! asking for the password, which the guest's own program does: nothing of it is kept here.

use std::io::{self, BufRead, Write};
use std::path::Path;

use dsx_files::lock::Lock;

/// The codes the guest's side ends with when it did not take the name, and when the user gave up before
/// there was a password. There is no new user then.
pub const NAME_NOT_TAKEN: i32 = 3;
pub const GIVEN_UP: i32 = 4;

/// What the name of a new user is.
pub const NO_NAME: &str =
    "A username starts with a lowercase letter or an underscore, and has only \
                           lowercase letters, digits, underscores and dashes, 32 at most.";

/// What making a user asks of the guest, and of whoever is at the terminal.
pub trait Asks {
    /// Makes the user, whose password is typed meanwhile, and gives the code that ended with.
    fn make(&mut self, user: &str) -> Result<i32, String>;
    /// The name that the user of the host has there.
    fn host_user(&self) -> String;
    fn say(&mut self, line: &str);
    /// The line that is typed after `question`; `None` when the input ended.
    fn ask(&mut self, question: &str) -> Result<Option<String>, String>;
}

/// Asks for a name until the guest `guest` has a user of it, and gives that. `None` when it was given up.
pub fn make(guest: &str, asks: &mut (impl Asks + ?Sized)) -> Result<Option<String>, String> {
    asks.say(&format!(
        "Create the default user of {guest}. The name need not be the one you have on this computer."
    ));
    let suggested = suggestion(&asks.host_user());
    let question = match suggested.as_str() {
        "" => "New username: ".to_owned(),
        name => format!("New username [{name}]: "),
    };
    loop {
        let Some(typed) = asks.ask(&question)? else {
            return Ok(None);
        };
        let user = match typed.trim() {
            "" => suggested.as_str(),
            typed => typed,
        };
        if !is_new_name(user) {
            asks.say(NO_NAME);
            continue;
        }
        match asks.make(user)? {
            0 => return Ok(Some(user.to_owned())),
            NAME_NOT_TAKEN => asks.say("Choose another name."),
            _ => return Ok(None),
        }
    }
}

/// The right to set up the user of `guest`, which one program at a time has, by the file `path`. Who comes
/// meanwhile sleeps until the other window is done.
pub fn hold(path: &Path, command: &str, guest: &str) -> Result<Lock, String> {
    let failed = |why: io::Error| format!("{}: {why}", path.display());
    if let Some(held) = Lock::take(path).map_err(failed)? {
        return Ok(held);
    }
    eprintln!("{command}: waiting until the default user of {guest} is set up in another window");
    Lock::wait(path).map_err(failed)
}

/// Asks for a line in the terminal that this program is in, as [`Asks::ask`] does.
pub fn ask_here(question: &str) -> Result<Option<String>, String> {
    let mut out = io::stdout();
    let mut line = String::new();
    let read = write!(out, "{question}")
        .and_then(|()| out.flush())
        .and_then(|()| io::stdin().lock().read_line(&mut line));
    match read {
        Ok(0) => Ok(None),
        Ok(_) => Ok(Some(line)),
        // Bytes that are no text are no name either.
        Err(why) if why.kind() == io::ErrorKind::InvalidData => Ok(Some("?".into())),
        Err(why) => Err(format!("the terminal: {why}")),
    }
}

/// The name that is offered for the first user on this computer.
pub fn offered_name() -> String {
    suggestion(&host_name())
}

/// The name that the host's user has there.
pub fn host_name() -> String {
    let named = ["USERNAME", "USER"].map(|name| std::env::var(name).ok());
    named.into_iter().flatten().next().unwrap_or_default()
}

/// Whether the name is one for a new user of every guest: what `useradd` of every distribution takes, and
/// macOS too.
pub fn is_new_name(name: &str) -> bool {
    let starts = |c: char| c.is_ascii_lowercase() || c == '_';
    name.len() <= 32
        && name.starts_with(starts)
        && (name.chars()).all(|c| starts(c) || c.is_ascii_digit() || c == '-')
}

/// The host user's name as one of a guest's; empty when nothing of it can be one.
fn suggestion(host_user: &str) -> String {
    let name: String = (host_user.trim().to_lowercase().chars())
        .map(|c| if c.is_whitespace() { '_' } else { c })
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || ['_', '-'].contains(c))
        .collect();
    let name = name.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
    let name: String = name.chars().take(32).collect();
    if name == "root" || name.chars().all(|c| c == '_') {
        String::new()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr1_the_offered_name_is_one_that_a_guest_takes() {
        for (host, offered) in [
            ("BREW", "brew"),
            ("Ana Kim", "ana_kim"),
            ("9-Ana.K", "anak"),
            ("한글", ""),
            ("한 글", ""),
            ("root", ""),
        ] {
            assert_eq!(suggestion(host), offered, "{host}");
            assert!(offered.is_empty() || is_new_name(offered));
        }
        for wrong in ["", "Ana", "1a", "-a", "a b", "a;b", &"a".repeat(33)] {
            assert!(!is_new_name(wrong), "{wrong}");
        }
    }
}
