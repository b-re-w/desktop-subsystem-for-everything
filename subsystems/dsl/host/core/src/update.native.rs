//! Linux and macOS: the package, which the host's own package manager installs. That needs the
//! administrator, whom `sudo` asks for in a terminal and the desktop without one.

use std::fs::File;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::process::{Command, Stdio};

use super::Setup;

/// The package is installed before this program ends.
pub const ENDS_FIRST: bool = true;

/// What the administrator runs, from the folder of the programs. It takes the package only with
/// the SHA-256 it is told, from a copy no user can change.
const INSTALLER: &str = "../packaging/install-update.sh";

/// Asks for the administrator on macOS. The words are given apart from the script, so none of
/// them is read as a part of it.
const ASK: &str = "on run argv
    do shell script (quoted form of item 1 of argv) & \" \" & (quoted form of item 2 of argv) ¬
        & \" \" & (quoted form of item 3 of argv) with administrator privileges
end run";

/// Which package is this computer's.
pub fn setup_kind() -> &'static str {
    if cfg!(target_os = "macos") {
        return "macos-arm64";
    }
    // A computer may have the tools of both, and one of them installed DSL.
    let known = Command::new("dpkg-query")
        .args([
            "--show",
            "--showformat=${db:Status-Status}",
            "desktop-subsystem-for-linux",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let is_deb = known.is_ok_and(|said| said.stdout == b"installed");
    match (is_deb, cfg!(target_arch = "aarch64")) {
        (true, false) => "linux-x64-deb",
        (true, true) => "linux-arm64-deb",
        (false, false) => "linux-x64-rpm",
        (false, true) => "linux-arm64-rpm",
    }
}

pub fn hold(path: &Path) -> io::Result<File> {
    File::open(path)
}

pub fn install(setup: &Setup, _state: &Path, version: &str) -> Result<(), String> {
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    let folder = own.parent().ok_or("this program is in no folder")?;
    let installer = folder.join(INSTALLER);
    let installer = std::fs::canonicalize(&installer)
        .map_err(|why| format!("{}: {why}", installer.display()))?;
    // SAFETY: it only says who the process runs as.
    let is_administrator = unsafe { libc::geteuid() } == 0;
    let mut command = if is_administrator {
        Command::new(&installer)
    } else {
        let mut ask = if io::stdin().is_terminal() {
            Command::new("sudo")
        } else if cfg!(target_os = "macos") {
            let mut ask = Command::new("/usr/bin/osascript");
            ask.args(["-e", ASK]);
            ask
        } else {
            Command::new("pkexec")
        };
        ask.arg(&installer);
        ask
    };
    let status = command
        .arg(&setup.path)
        .arg(&setup.sha256)
        .status()
        .map_err(|why| format!("{}: {why}", command.get_program().to_string_lossy()))?;
    if !status.success() {
        return Err(format!("the package was not installed: {status}"));
    }
    println!("DSL {version} is installed");
    Ok(())
}
