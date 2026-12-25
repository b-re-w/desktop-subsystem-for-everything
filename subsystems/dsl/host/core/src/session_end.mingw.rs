//! Windows tells the windows of a session that it ends, so a hidden one listens.

use dsx_transport::{Closer, Stop};
use dsx_window::compositor::shutdown::SignOutListener;

use crate::windows::names::WINDOW_NAMES;

/// Calls `end` when the user's session ends. Windows ends the process soon after `end` returned.
pub fn listen(end: impl Fn() + Send + Sync + 'static) {
    let stop = Stop::new();
    let listener = SignOutListener::start(&WINDOW_NAMES, stop.clone());
    // Both last as long as the process.
    std::mem::forget(stop.close_on_stop(Closer::new(end)));
    std::mem::forget(listener);
}
