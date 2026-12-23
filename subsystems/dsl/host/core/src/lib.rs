//! DSL's host side: its distributions, its one kernel process, and the service that runs them.
//!
//! - [`blank_disk`]: a distribution's disk for what changes, before its first start.
//! - [`distros`]: the distributions DSL offers and the ones a user installed.
//! - [`kernel`]: how the one kernel process starts, with every distribution.
//! - [`layout`]: what is where in the folder of a user's state.
//! - [`parts`]: where DSL's other parts (windows, integration, CUDA) join the service.
//! - [`places`]: where DSL keeps a user's state on this host.
//! - [`units`]: what DSL puts into a running distribution without changing its files.
//! - [`windows`]: the distributions' app windows as windows of the host.
//! - [`wsl`]: DSL beside WSL, which it never touches.

pub mod blank_disk;
pub mod distros;
pub mod integration;
pub mod kernel;
pub mod layout;
pub mod parts;
#[cfg_attr(windows, path = "places.mingw.rs")]
#[cfg_attr(target_os = "linux", path = "places.linux.rs")]
#[cfg_attr(target_os = "macos", path = "places.macos.rs")]
pub mod places;
pub mod starting;
pub mod units;
pub mod windows;
pub mod wsl;
