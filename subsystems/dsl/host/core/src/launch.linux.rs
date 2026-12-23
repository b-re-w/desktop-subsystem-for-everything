//! Linux: a service of the user's own service manager, which keeps it apart from the window or
//! the terminal it was asked for in and stops it when the user signs out.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::Launch;

/// What a service needs of the session's settings and its manager may not have been told.
const SESSION: [&str; 12] = [
    "DISPLAY",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_MESSAGES",
    "PATH",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_CURRENT_DESKTOP",
    "XDG_DATA_DIRS",
    "XDG_DATA_HOME",
    "XDG_SESSION_TYPE",
];

/// Whether the user has a service manager that runs.
fn is_managed() -> bool {
    std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|runtime| {
        std::path::Path::new(&runtime)
            .join("systemd/private")
            .exists()
    })
}

pub fn launch(launch: &Launch<'_>) -> Result<(), String> {
    if !is_managed() {
        return apart(launch);
    }
    let mut command = Command::new("systemd-run");
    command.args([
        "--user",
        "--quiet",
        "--collect",
        "--description=DSL",
        "--service-type=exec",
        // The service shuts the guest down itself; what is left after that is ended.
        "--property=KillMode=mixed",
        "--property=TimeoutStopSec=100",
    ]);
    for name in SESSION {
        if let Ok(value) = std::env::var(name) {
            command.arg(format!("--setenv={name}={value}"));
        }
    }
    command
        .arg("--")
        .arg(launch.program)
        .args(&launch.arguments);
    let done = match command.output() {
        Ok(done) => done,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return apart(launch),
        Err(why) => return Err(why.to_string()),
    };
    if done.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
    }
}

/// A process of a session of its own, on a host without such a manager.
fn apart(launch: &Launch<'_>) -> Result<(), String> {
    let mut command = Command::new(launch.program);
    command
        .args(&launch.arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: one call that may be made between a fork and an exec.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    command.spawn().map(drop).map_err(|why| why.to_string())
}

/// `--collect` has the manager forget it.
pub fn over() {}
