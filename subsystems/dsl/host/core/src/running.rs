//! One service, and one kernel, for each user at a time.
//!
//! The service holds a file while it runs. A service that crashed leaves its kernel to power the
//! guest off, which has the distributions' disks open until it is done, so the file counts as
//! held until that kernel is gone too.

use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};

use crate::layout;
use crate::lock::Lock;

#[cfg(windows)]
#[path = "running.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "running.native.rs"]
mod host;

/// Held while this process runs the user's guest, or keeps it from running.
#[derive(Debug)]
pub struct Running(#[cfg_attr(windows, allow(dead_code))] Lock);

impl Running {
    /// `None` while another service, or the kernel of one that crashed, runs.
    pub fn take(state: &Path) -> io::Result<Option<Running>> {
        match Lock::take(&layout::running(state))? {
            Some(lock) if !host::kernel_left(state, false)? => Ok(Some(Running(lock))),
            _ => Ok(None),
        }
    }

    /// [`Running::take`], sleeping until the one before is gone.
    pub fn wait(state: &Path) -> io::Result<Running> {
        let lock = Lock::wait(&layout::running(state))?;
        host::kernel_left(state, true)?;
        Ok(Running(lock))
    }

    /// Starts the kernel's program, which this then stands for as well.
    pub fn start(&self, state: &Path, kernel: &mut Command) -> io::Result<Child> {
        host::start(&self.0, state, kernel)
    }
}

/// How the kernel's program ended, as the host says it: its exit code, or the signal that ended it.
pub fn how_ended(status: ExitStatus) -> String {
    host::how_ended(status)
}
