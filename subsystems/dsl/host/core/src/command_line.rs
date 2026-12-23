//! The command after `dsl shell --`, as one line for the shell of the guest's user.
//!
//! The guest's shell reads it, as with `wsl.exe -- <command>`: a name the user gave a command
//! there works, and so does what the host's shell left for it.

#[cfg(windows)]
#[path = "command_line.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "command_line.native.rs"]
mod host;

/// The line for `command`, the words this program was given after `--`.
pub fn line(command: &[&str]) -> String {
    host::line(command)
}
