//! How DSW's programs on the host and its kernel's process find each other and talk.
//!
//! The kernel's process has the only way into the guest. It waits at one place for the programs that want something opened
//! there ([`programs`]), and at another for the window manager that it started itself ([`windows`]). Both are pipes that
//! only this user's programs get to. What is said on them is what the guest's own service says and hears
//! (`dsx-guest-windows`), and each end finds out first whether the other is of the same build.

#[cfg(windows)]
pub mod account;
#[cfg(windows)]
pub mod programs;
#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
pub use windows::{connect_manager, take, Came, ToKernel};
