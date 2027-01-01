//! What Windows does before another program ends a process of a distribution: it starts DSL's own
//! `dsl-notice.exe`, and the process finishes what it does for the kernel first.
//!
//! That is only so while the kernel's code runs in those processes, and the package says whether its programs
//! may be started so ([`keep`]).

use std::path::Path;

use dsx_apps::programs::ends::file_names;
use dsx_process::told_ends::{keep, Kept};
use dsx_setup::endings;

/// The program each process of a distribution runs as, and the one that is started before its end.
pub const PROGRAM: &str = "dsl-process.exe";
pub const NOTICE: &str = "dsl-notice.exe";

/// Reads what the package gives an action: the folder DSL is in, and what is behind a `|`.
pub fn read(data: &str) -> (&Path, &str) {
    let (folder, more) = data.split_once('|').unwrap_or((data, ""));
    (Path::new(folder.trim_end_matches(['\\', '/'])), more)
}

/// Sets it as this DSL needs it, or takes back what an earlier one set. The programs of apps, which an
/// update finds there, have names of their own.
pub fn follow(folder: &Path, trusted: bool) -> Result<Kept, String> {
    let apps = file_names(folder);
    let apps: Vec<&str> = apps.iter().map(String::as_str).collect();
    keep(&folder.join(PROGRAM), &apps, &folder.join(NOTICE), trusted)
}

/// Has it as it was before an installation or a removal that failed: `before` is what Windows had to start
/// then.
pub fn restore(folder: &Path, before: &str) -> Result<Kept, String> {
    follow(folder, !before.is_empty())
}

/// Takes it back in a removal.
pub fn remove(folder: &Path) -> Result<(), String> {
    endings::clear(&folder.join(NOTICE))
}
