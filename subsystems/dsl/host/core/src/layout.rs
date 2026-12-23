//! What is where, on every host.
//!
//! What a user has is in the folder of that user's state ([`crate::places::state`]):
//!
//! ```text
//! installed                          the installed distributions, one id per line
//! distros/<id>/system/system.erofs   a distribution's user space as its publisher made it
//! distros/<id>/data/data.img         all that the user and the distribution changed
//! ```
//!
//! What DSL ships is one copy for every user of the computer, beside its programs:
//!
//! ```text
//! dsl-kernel                         DSL's kernel image
//! dsl-first-files.cpio               the guest's first files, dsl-init as /init
//! ```

use std::path::{Path, PathBuf};

use crate::kernel::{DATA_FILE, SYSTEM_FILE};

pub fn installed(state: &Path) -> PathBuf {
    state.join("installed")
}

/// The folder of all that is a distribution's.
pub fn distribution(state: &Path, id: &str) -> PathBuf {
    state.join("distros").join(id)
}

/// The folder the kernel reads a distribution's user space from.
pub fn system(state: &Path, id: &str) -> PathBuf {
    distribution(state, id).join("system")
}

pub fn system_disk(state: &Path, id: &str) -> PathBuf {
    system(state, id).join(SYSTEM_FILE)
}

/// The folder the kernel writes the user's disk in.
pub fn data(state: &Path, id: &str) -> PathBuf {
    distribution(state, id).join("data")
}

pub fn data_disk(state: &Path, id: &str) -> PathBuf {
    data(state, id).join(DATA_FILE)
}

pub fn kernel_image(programs: &Path) -> PathBuf {
    programs.join("dsl-kernel")
}

pub fn first_files(programs: &Path) -> PathBuf {
    programs.join("dsl-first-files.cpio")
}

/// What the guest said on its console since DSL was started from the start menu.
pub fn log(state: &Path) -> PathBuf {
    state.join("dsl.log")
}

/// What the user chose for one distribution: gone with it.
pub fn settings(state: &Path, id: &str) -> PathBuf {
    distribution(state, id).join("settings")
}

/// The apps' icons, and which entries of the host's start menu are DSL's.
pub fn apps(state: &Path) -> PathBuf {
    state.join("apps")
}
