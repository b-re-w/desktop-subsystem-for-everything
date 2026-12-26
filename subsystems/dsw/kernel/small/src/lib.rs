//! A kernel of a few lines in the memory of every app's compartment, as DSW has the real one there. It
//! tells of itself whether its work was done right, so the tests can end and stop its apps wherever
//! they are.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "guest.linuxX64.rs"]
pub mod guest;
