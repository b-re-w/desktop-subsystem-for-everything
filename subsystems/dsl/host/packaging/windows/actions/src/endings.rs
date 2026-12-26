//! What Windows does before another program ends a process of a distribution: it starts DSL's own
//! `dsl-notice.exe`, and the process finishes what it does for the kernel first.
//!
//! The package says whether it is to be so. It is only in a package that is signed, or in a development build:
//! a security program may look twice at a program that nobody signed and that is started as others end.

use std::path::Path;

use dsx_process::told_ends;
use dsx_setup::endings;

/// The program each process of a distribution runs as, and the one that is started before its end.
pub const PROGRAM: &str = "dsl-process.exe";
pub const NOTICE: &str = "dsl-notice.exe";

/// Reads what the package gives an action: the folder DSL is in, and after a `|` whether ends are told of
/// there (`1`).
pub fn read(data: &str) -> (&Path, bool) {
    let (folder, told) = data.split_once('|').unwrap_or((data, ""));
    (Path::new(folder.trim_end_matches(['\\', '/'])), told == "1")
}

/// Has Windows do so, or takes it back when the package is not to. A Windows that does not wait for the
/// program has nothing set: each end would only take longer.
pub fn follow(folder: &Path, told: bool) -> Result<&'static str, String> {
    if !told {
        remove(folder)?;
        return Ok("nothing is started before a process is ended");
    }
    let program = folder.join(PROGRAM);
    endings::set(&[PROGRAM], &folder.join(NOTICE))?;
    let seen = told_ends::is_waited_for(&program)
        .map_err(|why| format!("ending a process to see what Windows does: {why}"))
        .and_then(|waits| match waits {
            true => endings::note_tried(&program),
            false => Err("this Windows does not wait before it lets a program be ended".to_owned()),
        });
    match seen {
        Ok(()) => Ok("dsl-notice.exe is started before a process is ended"),
        Err(why) => Err(match remove(folder) {
            Ok(()) => why,
            Err(left) => format!("{why}; {left}"),
        }),
    }
}

/// Takes back what [`follow`] did, in a rollback or a removal.
pub fn remove(folder: &Path) -> Result<(), String> {
    endings::clear(&folder.join(NOTICE))
}
