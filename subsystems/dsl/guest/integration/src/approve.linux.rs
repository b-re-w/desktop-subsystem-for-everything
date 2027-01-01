//! Asks the host's user in `sudo`'s place, before it asks for the password. PAM runs this as root.

use std::os::unix::process::parent_id;
use std::path::Path;

use crate::approval::{asks_nobody, Answer, By, Request};
use crate::door::{ask, Asked};
use crate::session::{MAIN, USERS};

/// The user whose apps the host opens, by number.
pub fn main_user() -> Option<u32> {
    let main = std::fs::read_link(Path::new(USERS).join(MAIN)).ok()?;
    main.to_str()?.parse().ok()
}

/// What the kernel says that the process `id` runs: its file, and its words as a shell would take them.
pub fn runs(id: u32) -> (String, Vec<String>) {
    let file = std::fs::read_link(format!("/proc/{id}/exe"));
    let file = file.map(|it| it.to_string_lossy().into_owned());
    let words = std::fs::read(format!("/proc/{id}/cmdline")).unwrap_or_default();
    let words = words.strip_suffix(b"\0").unwrap_or(&words);
    let words = words.split(|byte| *byte == 0);
    let words = words.map(|word| String::from_utf8_lossy(word).into_owned());
    (file.unwrap_or_default(), words.collect())
}

/// `Ok` is the consent. Without it `sudo` asks for the password.
pub fn main() -> Result<(), String> {
    let user = std::env::var("PAM_USER").map_err(|_| "only PAM runs this")?;
    let users = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let known = crate::user::named(&users, &user).ok_or("there is no such user")?;
    if main_user() != Some(known.uid) {
        return Err("the host's user is another one".into());
    }
    let (_, words) = runs(parent_id());
    if asks_nobody(words.iter().map(String::as_str)) {
        return Err("nobody is to be asked".into());
    }
    // The line has what it is to run.
    let asked = Request {
        by: By::Sudo,
        user,
        is_own: true,
        was_wrong: false,
        program: "sudo".into(),
        command: words.join(" "),
        problem: String::new(),
    };
    match Answer::read(&ask(&Asked::Root(asked))?)? {
        Answer::Approved => Ok(()),
        _ => Err("the host's user did not consent".into()),
    }
}
