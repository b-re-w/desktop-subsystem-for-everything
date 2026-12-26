//! macOS: Terminal opens a window for a settings file, which says what runs in it.

use std::path::Path;
use std::process::Command;

use dsx_process::terminal::{host, profile, NameBegins};

use crate::distros::display_name;
use crate::layout;

pub fn open(program: &Path, state: &Path, id: &str) -> Result<(), String> {
    let words = std::iter::once(program.to_owned()).chain(super::words(state, id));
    let command = words.map(|word| word.to_string_lossy().into_owned());
    let profile = profile(
        NameBegins::Label,
        "DSL",
        &display_name(id),
        command.collect(),
        "",
        "~",
    );
    let file = layout::distribution(state, id).join(host::file_name(&profile));
    std::fs::write(&file, host::settings_plist(&profile))
        .map_err(|why| format!("{}: {why}", file.display()))?;
    let opened = Command::new("open")
        .args(["-a", "Terminal"])
        .arg(&file)
        .status();
    match opened {
        Ok(done) if done.success() => Ok(()),
        Ok(done) => Err(format!("Terminal did not open: {done}")),
        Err(why) => Err(format!("open: {why}")),
    }
}
