//! DSW's sandbox: apps of the host's own system, each shut in with files and settings of its own.
//!
//! What is decided here is the same however the host shuts an app in: what an app may use, how one
//! is installed, run and removed, and what the user is told when one cannot run here. What the host
//! does for it is behind [`sandbox::Platform`].
//!
//! - [`app`]: an installed app, its programs and what it may use, as it is written down.
//! - [`sandbox`]: installing, running and removing.
//! - [`notice`]: the words for an app that cannot run in the sandbox.

pub mod app;
pub mod notice;
pub mod sandbox;
