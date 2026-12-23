//! Windows tells the windows of a session that it ends, so a hidden one listens.

use dsx_transport::{Closer, Stop};
use dsx_window::compositor::shutdown::SignOutListener;
use dsx_window::window_names::WindowNames;

/// The names of DSL's windows on the desktop.
const NAMES: WindowNames = WindowNames {
    task_window_class: "DslAppWindow",
    task_property: "DslTaskId",
    first_frame_property: "DslFirstFramePresented",
    first_shown_property: "DslFirstFrameShown",
    trace_press_message: "DslTracePress",
    marks_event: r"Local\dsl-window-marks",
    window_manager_class: "DslWindowManager",
    pass_to_window_manager: "DslPassForeground",
    quit_event: r"Local\dsl-hostd-quit",
    thread_prefix: "dsl",
    class_prefix: "Dsl",
};

/// Calls `end` when the user's session ends. Windows ends the process soon after `end` returned.
pub fn listen(end: impl Fn() + Send + Sync + 'static) {
    let stop = Stop::new();
    let listener = SignOutListener::start(&NAMES, stop.clone());
    // Both last as long as the process.
    std::mem::forget(stop.close_on_stop(Closer::new(end)));
    std::mem::forget(listener);
}
