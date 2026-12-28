//! `dsw-picture-probe`: what the capture of a window gives, measured with windows of its own on the desktop of whoever
//! runs it. It takes about half a minute, says each result in a line, and leaves nothing behind.
//!
//! ```text
//! dsw-picture-probe [--software]
//! ```
//!
//! With `--software` Windows' own software draws the pictures, as in a guest without a processor for graphics. The
//! windows themselves are put together as this computer always does it.

fn main() {
    #[cfg(windows)]
    inside::run();
    #[cfg(not(windows))]
    println!("only Windows has such pictures");
}

#[cfg(windows)]
#[path = "probe.mingw.rs"]
mod inside;
