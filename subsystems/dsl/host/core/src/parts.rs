//! The one place where DSL's parts join the host service (`dsl-hostd`).
//!
//! The base system (the kernel process and the distributions) is the service itself. Every other
//! part is a [`Part`] listed in [`parts`]:
//!
//! - `windows` (`src/windows/`): one host window for each app window, with input, the clipboard
//!   and the input method;
//! - `integration` (`src/integration/`): the start menu, sound and file sharing;
//! - `cuda` (`subsystems/dsl/host/cuda/`): the CUDA driver API on the host's GPU.
//!
//! A part names the programs of the host the guest reaches ([`Part::links`]), which the kernel
//! process is started with, and is told when the guest runs and when it stopped. The guest's
//! side of a part registers in `guest/init/src/parts.rs`.

use std::path::Path;

/// What a part is told when the guest runs.
pub struct Running<'a> {
    /// The installed distributions, by id, in order.
    pub distributions: &'a [String],
    /// The folder DSL keeps the user's state in.
    pub state: &'a Path,
}

/// A part of DSL beside the base system.
pub trait Part: Send {
    /// Its name, for the log.
    fn name(&self) -> &'static str;

    /// The programs of the host the guest reaches: the name the guest opens as
    /// `/dev/host-<name>`, and the pipe (or socket) of the host that answers it. The part
    /// listens there before [`Part::started`] is called.
    fn links(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// The guest runs.
    fn started(&mut self, _running: &Running<'_>) {}

    /// The guest stopped.
    fn stopped(&mut self) {}
}

/// Every part, in the order they start.
pub fn parts() -> Vec<Box<dyn Part>> {
    #[allow(unused_mut)]
    let mut parts: Vec<Box<dyn Part>> = Vec::new();
    #[cfg(target_os = "linux")]
    parts.push(Box::new(crate::windows::Windows::new()));
    // Each part adds itself here: parts.push(Box::new(<its type>::new()));
    parts
}

/// The links of every part.
pub fn links(parts: &[Box<dyn Part>]) -> Vec<(String, String)> {
    parts.iter().flat_map(|part| part.links()).collect()
}
