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

use std::path::{Path, PathBuf};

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

    /// Folders of the host's own system that the guest reads, by the name the guest mounts each
    /// by, as the one a driver's libraries are in.
    fn folders(&self) -> Vec<(String, PathBuf)> {
        Vec::new()
    }

    /// Nodes of the host's drivers that the kernel serves devices of the guest's from.
    fn nodes(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Words of the kernel's command line for the guest's side of the part.
    fn words(&self) -> Vec<String> {
        Vec::new()
    }

    /// The guest runs.
    fn started(&mut self, _running: &Running<'_>) {}

    /// The guest stopped.
    fn stopped(&mut self) {}
}

/// Every part, in the order they start.
pub fn parts() -> Vec<Box<dyn Part>> {
    // A host may have none of them, or one.
    #[allow(unused_mut, clippy::vec_init_then_push)]
    let mut parts: Vec<Box<dyn Part>> = Vec::new();
    // Each part adds itself here: parts.push(Box::new(<its type>::new()));
    #[cfg(any(windows, target_os = "linux"))]
    parts.push(Box::new(crate::cuda::Cuda::new()));
    parts
}

/// The links of every part.
pub fn links(parts: &[Box<dyn Part>]) -> Vec<(String, String)> {
    parts.iter().flat_map(|part| part.links()).collect()
}

/// What every part has the kernel process given beside its links.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Given {
    /// [`Part::folders`].
    pub folders: Vec<(String, PathBuf)>,
    /// [`Part::nodes`].
    pub nodes: Vec<PathBuf>,
    /// [`Part::words`].
    pub words: Vec<String>,
}

/// What every part gives.
pub fn given(parts: &[Box<dyn Part>]) -> Given {
    Given {
        folders: parts.iter().flat_map(|part| part.folders()).collect(),
        nodes: parts.iter().flat_map(|part| part.nodes()).collect(),
        words: parts.iter().flat_map(|part| part.words()).collect(),
    }
}
