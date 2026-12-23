//! DSL's host side: its distributions, its one kernel process, and the service that runs them.
//!
//! - [`blank_disk`]: a distribution's disk for what changes, before its first start.
//! - [`distros`]: the distributions DSL offers and the ones a user installed.
//! - [`fetch`]: downloads a publisher's image.
//! - [`image`]: makes a distribution's disk from its publisher's image, on any host.
//! - [`install`]: installs and removes distributions, whole or not at all.
//! - [`integration`]: the guest's apps, sound and files on the host, and the host's in the guest.
//! - [`kernel`]: how the one kernel process starts, with every distribution.
//! - [`layout`]: what is where in the folder of a user's state.
//! - [`lock`]: a file that one process at a time holds.
//! - [`parts`]: where DSL's other parts (windows, integration, CUDA) join the service.
//! - [`places`]: where DSL keeps a user's state on this host.
//! - [`starting`]: starts the service for a program that needs it.
//! - [`units`]: what DSL puts into a running distribution without changing its files.
//! - [`wsl`]: DSL beside WSL, which it never touches.

pub mod blank_disk;
pub mod distros;
pub mod fetch;
pub mod image;
pub mod install;
pub mod integration;
pub mod kernel;
pub mod layout;
pub mod lock;
pub mod parts;
#[cfg_attr(windows, path = "places.mingw.rs")]
#[cfg_attr(target_os = "linux", path = "places.linux.rs")]
#[cfg_attr(target_os = "macos", path = "places.macos.rs")]
pub mod places;
pub mod starting;
pub mod units;
pub mod wsl;
