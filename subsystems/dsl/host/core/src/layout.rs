//! What is where in the folder of a user's state ([`crate::places::state`]), on every host.
//!
//! ```text
//! installed                     the installed distributions, one id per line
//! distros/<id>/root.ext4        a distribution's disk
//! kernel/dsl-kernel             DSL's kernel image
//! kernel/dsl-first-files.cpio   the guest's first files, dsl-init as /init
//! ```

use std::path::{Path, PathBuf};

use crate::kernel::DISK_FILE;

pub fn installed(state: &Path) -> PathBuf {
    state.join("installed")
}

/// The folder the kernel mounts a distribution's disk from.
pub fn distribution(state: &Path, id: &str) -> PathBuf {
    state.join("distros").join(id)
}

pub fn disk(state: &Path, id: &str) -> PathBuf {
    distribution(state, id).join(DISK_FILE)
}

pub fn kernel_image(state: &Path) -> PathBuf {
    state.join("kernel").join("dsl-kernel")
}

pub fn first_files(state: &Path) -> PathBuf {
    state.join("kernel").join("dsl-first-files.cpio")
}
