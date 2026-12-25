//! A profile for each distribution in the host's terminal program, which opens its shell in the
//! home folder. What a profile holds and how it is written is the core's
//! ([`dsx_process::terminal`]); which profiles there are, for the user's distributions, is here.
//!
//! They are written as a distribution is installed or removed, and looked at again as DSL starts,
//! since a DSL that is installed again finds the distributions of before.

use std::path::Path;

#[cfg(windows)]
#[path = "terminal_profiles.mingw.rs"]
mod host;

/// Has the user's terminal program list the distributions `ids` and no others of DSL's. Another
/// state than the user's own, as a test has, is nothing the user's terminal lists.
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn follow(state: &Path, ids: &[String]) -> Result<(), String> {
    #[cfg(windows)]
    if crate::places::state().is_some_and(|own| own == state) {
        return host::follow(ids).map_err(|why| format!("the terminal's profiles: {why}"));
    }
    Ok(())
}
