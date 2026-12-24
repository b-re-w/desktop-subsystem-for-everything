//! The sound of a distribution's apps, played and recorded by the host as any program's is.
//!
//! The apps speak PulseAudio's protocol, which every sound library of a distribution does;
//! PipeWire's own apps reach it through PipeWire's tunnel. Each stream of an app goes to the
//! host on a connection of its own, so the host's mixer has each as that app and mixes them.
//! Nothing here mixes, and nothing runs while no app has a connection.

pub mod buffer;
pub mod convert;
#[cfg(unix)]
pub mod host;
#[cfg(unix)]
pub mod server;
pub mod stream_format;
