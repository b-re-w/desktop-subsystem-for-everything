//! What DSW's windows go by on a desktop, and how its programs find each other there.

use dsx_window::compositor::log::LogNames;
use dsx_window::window_names::WindowNames;

pub const WINDOW_NAMES: WindowNames = WindowNames {
    task_window_class: "DswAppWindow",
    task_property: "DswTaskId",
    first_frame_property: "DswFirstFramePresented",
    first_shown_property: "DswFirstFrameShown",
    trace_press_message: "DswTracePress",
    marks_event: r"Local\dsw-window-marks",
    window_manager_class: "DswWindowManager",
    pass_to_window_manager: "DswPassForeground",
    quit_event: r"Local\dsw-wm-quit",
    thread_prefix: "dsw",
    class_prefix: "Dsw",
};

pub const MANAGER_LOG: LogNames = LogNames {
    program: "dsw-wm",
    input_trace_env: "DSW_INPUT_TRACE",
    resize_trace_env: "DSW_RESIZE_TRACE",
};

pub const APP_WINDOW_LOG: LogNames = LogNames {
    program: "dsw-app-window",
    ..MANAGER_LOG
};

/// The program that has the windows of one app, beside the window manager.
pub const APP_WINDOW: &str = "dsw-app-window.exe";

/// The place of the window manager that the program is one of: what all of its places begin with.
pub const PLACE_ARGUMENT: &str = "--place";

/// Where the apps' window programs connect.
pub fn hosts(place: &str) -> String {
    format!("{place}-hosts")
}

/// Where they send what the user does in the windows.
pub fn input(place: &str) -> String {
    format!("{place}-input")
}
