//! Tells the host what the user installed, once dpkg or apt did it: the features of the distribution's system
//! that it is for are the user's choice then, and never go by themselves.
//!
//! dpkg runs this after every change, whichever program had it made, so what was not in the publisher's image
//! is known. That the user named a package which was there already is known to apt alone, which runs this as
//! one of its hooks and says it in JSON over a socket
//! (<https://salsa.debian.org/apt-team/apt/-/blob/main/doc/json-hooks-protocol.md>).

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::FromRawFd;
use std::time::Duration;

use dsl_integration_protocol::packages::installed;
use dsl_integration_protocol::{decode, encode, greet, Body, Installed, FEATURES_LINK};
use dsx_transport::host_link;
use serde_json::Value;

const STATUS: &str = "/var/lib/dpkg/status";
/// The variable by which apt says which descriptor its socket is.
const SOCKET: &str = "APT_HOOK_SOCKET";
/// The host has nothing to wait for as it answers.
const ANSWER: Duration = Duration::from_secs(10);

/// An installation never fails for this: whoever runs it is only told.
pub fn main() {
    let done = match std::env::var(SOCKET) {
        Ok(socket) => named(&socket).and_then(|named| match named.is_empty() {
            true => Ok(()),
            false => tell(named),
        }),
        Err(_) => tell(Vec::new()),
    };
    if let Err(why) = done {
        eprintln!("dsl: what was installed is not told to the host: {why}");
    }
    // What a start runs may be another now. That is found out without whoever installs waiting for it.
    let _ = std::process::Command::new("systemctl")
        .args(["start", "--no-block", crate::units::STARTS_AGAIN])
        .stderr(std::process::Stdio::null())
        .status();
}

/// The packages the user named, when apt says that it installed them.
fn named(socket: &str) -> Result<Vec<String>, String> {
    let number: i32 = socket
        .parse()
        .map_err(|_| "apt gave no socket".to_owned())?;
    // SAFETY: the descriptor that apt made for this program, which nothing else here has.
    let socket = unsafe { File::from_raw_fd(number) };
    talk(&mut BufReader::new(&socket), &mut &socket).map_err(|why| why.to_string())
}

/// Has apt's words, each a line with an empty one after it.
fn talk(from: &mut dyn BufRead, to: &mut dyn Write) -> io::Result<Vec<String>> {
    let mut line = String::new();
    loop {
        line.clear();
        if from.read_line(&mut line)? == 0 {
            return Ok(Vec::new());
        }
        let Ok(said) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match said["method"].as_str() {
            Some("org.debian.apt.hooks.hello") => {
                to.write_all(
                    b"{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{\"version\":\"0.1\"}}\n\n",
                )?;
                to.flush()?;
            }
            Some("org.debian.apt.hooks.install.post") => return Ok(of_post(&said["params"])),
            Some("org.debian.apt.hooks.bye") => return Ok(Vec::new()),
            _ => {}
        }
    }
}

/// The names in the words of `apt install`: `python3`, `python3:amd64`, `python3=3.12`, `python3/noble`, `python3+`. A
/// word with a `-` at its end is one to remove. A file or a pattern names packages that the changes tell.
fn of_post(params: &Value) -> Vec<String> {
    if !matches!(params["command"].as_str(), Some("install" | "reinstall")) {
        return Vec::new();
    }
    let words = params["search-terms"].as_array().into_iter().flatten();
    let mut named = Vec::new();
    let mut is_told = false;
    for word in words.filter_map(Value::as_str) {
        if word.starts_with(['.', '/']) || word.contains(['*', '?', '^', '$', '~']) {
            is_told = true;
        } else if !word.ends_with('-') {
            let end = word.find([':', '=', '/']).unwrap_or(word.len());
            let name = &word[..end];
            // `g++` is a package.
            named.push(name.to_owned());
            named.extend(name.strip_suffix('+').map(str::to_owned));
        }
    }
    if is_told {
        let changed = params["packages"].as_array().into_iter().flatten();
        let chosen = changed.filter(|one| one["automatic"] != Value::Bool(true));
        named.extend(chosen.filter_map(|one| Some(one["name"].as_str()?.to_owned())));
    }
    named
}

fn tell(named: Vec<String>) -> Result<(), String> {
    let status = std::fs::read(STATUS).map_err(|why| format!("{STATUS}: {why}"))?;
    let packages = installed(&String::from_utf8_lossy(&status));
    let distribution = std::fs::read_to_string("/run/dsl/id").map_err(|why| why.to_string())?;
    let link = host_link::link(FEATURES_LINK).map_err(|why| why.to_string())?;
    let link = link.ok_or("the kernel has no such link of the host's")?;
    let mut host = host_link::framed(link);
    greet(&mut *host, crate::BUILD).map_err(|why| why.to_string())?;
    let body = Body::Installed(Installed {
        distribution: distribution.trim().to_owned(),
        named,
        packages,
    });
    host.send(&encode(body)).map_err(|why| why.to_string())?;
    let answer = host.recv(Some(ANSWER)).map_err(|why| why.to_string())?;
    match decode(&answer)? {
        Some(Body::Opened(opened)) if opened.error.is_empty() => Ok(()),
        Some(Body::Opened(opened)) => Err(opened.error),
        _ => Err("the host answered something else".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(method: &str, params: &str) -> String {
        format!("{{\"jsonrpc\":\"2.0\",\"method\":\"org.debian.apt.hooks.{method}\",\"params\":{params}}}\n\n")
    }

    #[test]
    fn x_fr38_apt_says_which_packages_the_user_named() {
        let params =
            r#"{"command":"install","search-terms":["python3=3.12","g++","vim-","./own.deb"],
            "packages":[{"name":"own","automatic":false},{"name":"libown","automatic":true}]}"#
                .replace('\n', "");
        let all = [
            said("hello", r#"{"versions":["0.1","0.2"]}"#),
            said("install.post", &params),
            said("bye", "{}"),
        ];
        let mut answers = Vec::new();
        let named = talk(&mut all.concat().as_bytes(), &mut answers).unwrap();
        assert_eq!(named, ["python3", "g++", "g+", "own"]);
        let answers = String::from_utf8(answers).unwrap();
        // apt takes a line with this word in it for a refusal.
        assert!(answers.contains("\"0.1\"") && !answers.contains("error"));
        assert!(answers.ends_with("\n\n") && answers.matches('\n').count() == 2);
    }

    #[test]
    fn x_fr38_what_is_no_installation_names_nothing() {
        for (method, params) in [
            (
                "install.pre-prompt",
                r#"{"command":"install","search-terms":["vim"]}"#,
            ),
            (
                "install.fail",
                r#"{"command":"install","search-terms":["vim"]}"#,
            ),
            (
                "install.post",
                r#"{"command":"remove","search-terms":["vim"]}"#,
            ),
            ("install.post", "{}"),
        ] {
            let all = [said("hello", "{}"), said(method, params), said("bye", "{}")];
            let named = talk(&mut all.concat().as_bytes(), &mut Vec::new()).unwrap();
            assert!(named.is_empty(), "{method} {params}");
        }
    }
}
