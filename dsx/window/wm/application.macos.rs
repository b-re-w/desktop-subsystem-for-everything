//! The application a window manager is where it has no window of its own: its main thread runs AppKit, which
//! says when the screens change and which app is in front, and makes what a pasteboard asks for.

use objc2::msg_send;
use objc2::runtime::AnyObject;

use crate::objc::{class, is_main_thread};

/// Runs the application on the main thread until [`end`] is called. The screens are measured from the
/// start on ([`super::screens::watch`]). `started` is called once before it runs; when it fails, nothing
/// runs.
pub fn run(started: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    if !is_main_thread() {
        return Err("the window manager's application must run on the main thread".into());
    }
    // SAFETY: AppKit's own calls, on the main thread.
    unsafe {
        let app: *mut AnyObject = msg_send![class(c"NSApplication")?, sharedApplication];
        // An accessory: no Dock icon and no menu bar.
        let _: bool = msg_send![app, setActivationPolicy: 1isize];
        super::screens::watch();
        started()?;
        let _: () = msg_send![app, run];
    }
    Ok(())
}

/// Ends [`run`] from any thread. What is still to be done on the main thread is done first.
pub use super::widgets::end;
