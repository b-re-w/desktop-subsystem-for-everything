//! Android runs a program of an app on a day only through the app itself (its `JobScheduler`, which code of the app's
//! in Java asks). This program cannot ask it, and says so. What nobody uses goes as the subsystem is used next.

use super::{Run, Whose};

pub(super) fn ask(run: &Run) -> Result<(), String> {
    Err(format!(
        "Android runs {} on a day only when the app itself asks for it (day {} of its own count)",
        run.of.program.display(),
        run.day
    ))
}

/// Nothing was asked for.
pub(super) fn forget(_name: &str, _whose: Whose) -> Result<(), String> {
    Ok(())
}
