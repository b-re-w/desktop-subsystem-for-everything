//! What Windows does before another program ends a process of a distribution: it starts DSL's own
//! `dsl-notice.exe`, and the process finishes what it does for the kernel first.
//!
//! That is only so while the kernel's code runs in those processes, and the package says whether its programs
//! may be started so ([`told_ends::Told`]).

use std::path::Path;

use dsl_host_core::kernel::KERNEL_INSIDE;
use dsx_process::told_ends::{keep, Kept, Told};
use dsx_setup::endings;

/// The program each process of a distribution runs as, and the one that is started before its end.
pub const PROGRAM: &str = "dsl-process.exe";
pub const NOTICE: &str = "dsl-notice.exe";

/// Reads what the package gives an action: the folder DSL is in, and what is behind a `|`.
pub fn read(data: &str) -> (&Path, &str) {
    let (folder, more) = data.split_once('|').unwrap_or((data, ""));
    (Path::new(folder.trim_end_matches(['\\', '/'])), more)
}

/// Sets it as this DSL needs it, or takes back what an earlier one set.
pub fn follow(folder: &Path, trusted: bool) -> Result<Kept, String> {
    let inside = KERNEL_INSIDE;
    put(folder, Told { inside, trusted })
}

/// Has it as it was before an installation or a removal that failed: `before` is what Windows had to start
/// then.
pub fn restore(folder: &Path, before: &str) -> Result<Kept, String> {
    let was = !before.is_empty();
    let told = Told {
        inside: was,
        trusted: was,
    };
    put(folder, told)
}

fn put(folder: &Path, told: Told) -> Result<Kept, String> {
    keep(&folder.join(PROGRAM), &[], &folder.join(NOTICE), told)
}

/// Takes it back in a removal.
pub fn remove(folder: &Path) -> Result<(), String> {
    endings::clear(&folder.join(NOTICE))
}
