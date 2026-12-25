//! Linux: the first terminal program that the desktop has.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use dsl_integration_protocol::terminals::TERMINALS;

pub fn open(program: &Path, state: &Path, id: &str) -> Result<(), String> {
    for (terminal, before) in TERMINALS {
        let started = Command::new(terminal)
            .args(before)
            .arg(program)
            .args(super::words(state, id))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Ok(_) => return Ok(()),
            Err(why) if why.kind() == io::ErrorKind::NotFound => {}
            Err(why) => return Err(format!("{terminal}: {why}")),
        }
    }
    Err(format!(
        "there is no terminal program to ask in; run `dsl shell -d {id}` in a terminal"
    ))
}
