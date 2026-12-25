//! Windows: DSL's own setup.exe, which shows how far it is, asks for the administrator's approval
//! and shuts every user's distributions down before it replaces a file.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use super::Setup;
use crate::layout;

/// Setup goes on after this program, which it ends with every other one of DSL's.
pub const ENDS_FIRST: bool = false;

/// Which setup file is this computer's.
pub fn setup_kind() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "windows-arm64"
    } else {
        "windows-x64"
    }
}

/// Opens the file so that others can only read it.
pub fn hold(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

/// Starts setup and leaves it to itself. It closes when it is done, and stays to say what went
/// wrong.
pub fn install(setup: &Setup, state: &Path, version: &str) -> Result<(), String> {
    let log = layout::update_log(state);
    Command::new(&setup.path)
        .args(["/passive", "/norestart", "/log"])
        .arg(&log)
        .arg("DSL_SHOW_FAILURE=1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|why| format!("{}: {why}", setup.path.display()))?;
    println!(
        "setup installs DSL {version} in a window of its own; its log is {}",
        log.display()
    );
    Ok(())
}
