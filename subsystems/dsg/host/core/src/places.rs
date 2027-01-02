//! Where DSG keeps a user's state, and where its programs and the guest reach the user's service. A
//! state has places of its own, so a test's service and the user's are apart.

use std::io;
use std::path::{Path, PathBuf};

#[cfg_attr(windows, path = "places.mingw.rs")]
#[cfg_attr(not(windows), path = "places.native.rs")]
mod host;

/// Where the service answers `dsg`.
pub const SERVICE: &str = "service";
/// Where the program that starts the service hears how that went.
pub const TOLD: &str = "told";
/// Where the service answers the guest.
pub const GUEST: &str = "guest";

/// The folder of the user's state.
pub fn state() -> Option<PathBuf> {
    host::state()
}

/// The place `name` of the service that keeps its state in `state`.
pub fn place(state: &Path, name: &str) -> String {
    let state = std::path::absolute(state).unwrap_or_else(|_| state.to_owned());
    host::place(&state, name)
}

/// Makes the folders of the state and its places, which only the user may look into.
pub fn make_folders(state: &Path) -> io::Result<()> {
    host::make_folders(state)
}

/// Held by the service while its kernel runs.
pub fn running(state: &Path) -> PathBuf {
    state.join("running")
}

/// The disk with what the user writes.
pub fn data(state: &Path) -> PathBuf {
    state.join("data.hfs")
}

/// There once the guest has a user whom its shells are opened for.
pub fn has_user(state: &Path) -> PathBuf {
    state.join("user")
}

/// Held by the terminal that asks for that user.
pub fn asking(state: &Path) -> PathBuf {
    state.join("asking")
}

/// What the kernel said since the service last started it.
pub fn kernel_log(state: &Path) -> PathBuf {
    state.join("kernel.log")
}

/// The same of the last one that did not end as it should, which a new start does not write over.
pub fn failed_log(state: &Path) -> PathBuf {
    state.join("kernel-failed.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr7_each_state_has_places_of_its_own_that_every_program_finds() {
        let here = std::env::current_dir().unwrap();
        let one = Path::new("one");
        assert_eq!(place(one, SERVICE), place(&here.join("one"), SERVICE));
        assert_ne!(place(one, SERVICE), place(Path::new("two"), SERVICE));
        assert_ne!(place(one, SERVICE), place(one, GUEST));
    }
}
