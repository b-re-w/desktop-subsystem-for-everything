//! What DSW does with the apps of its guest, whatever the host shows them with.
//!
//! What is decided here is the same on every host: what an app may use, how one is installed, run and
//! removed, and what the host shows of it. The apps run in the guest, on its own kernel, and what is
//! done there is behind [`sandbox::Guest`]. What the host keeps and shows is behind [`sandbox::Host`].
//!
//! - [`app`]: an installed app, its programs and what it may use, as it is written down.
//! - [`sandbox`]: installing, running and removing.
//! - [`shown`]: what the host's taskbar knows an app's windows by.
//! - [`paths`]: comparing paths as the guest and a host with the same system do.

pub mod app;
pub mod paths;
pub mod sandbox;
pub mod shown;
