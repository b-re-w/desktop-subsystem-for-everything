//! The picture of one window of the guest's, for the agent of its session (`guest/windows`).
//!
//! It is Windows' own capture of a window (`Windows.Graphics.Capture`), which has a window whole, whatever covers it and
//! wherever it is, and tells of each new picture by an event with the parts that are new. Windows shows a frame around
//! the window on the guest's own screen meanwhile. That one is no part of the window, and so not of its picture.
//!
//! The picture is kept in memory that the processor reads, and only what is new goes there.

#[cfg(windows)]
#[path = "lib.mingw.rs"]
mod inside;
#[cfg(windows)]
pub use inside::{has_processor, is_supported, Capture, Drawer, Picture};
