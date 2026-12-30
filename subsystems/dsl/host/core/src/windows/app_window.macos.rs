//! The program that has one app's windows on a Mac. Every app has a process of its own, so one whose
//! window hangs or crashes takes no other's with it, and the Dock has the app.
//!
//! The windows are the shared window layer's. This gives it DSL's names and looks, and its way to
//! the window manager.

use std::path::Path;
use std::sync::Arc;

use dsx_api::settings::PlacesIn;
use dsx_process::follower::{NoStarts, ServiceStarts};
use dsx_protocol::window_host::types::Attach;
use dsx_window::accessibility::Role;
use dsx_window::compositor::dock_menu::{DockShortcut, DockShortcuts};
use dsx_window::compositor::window_host::{
    run_window_host, start_desktop_drag, HostGuest, MacHostRun,
};
use dsx_window::compositor::window_tasks::WindowTasks;
use dsx_window::drag::hear_drags;
use dsx_window::program_names;
use dsx_window::ui_automation::{TaskTrees, TreeWatch};

use super::drags::{self, Over};
use super::names::{self, APP_WINDOW_NAMES, PICTURES_ARGUMENT};
use super::program::value;
use super::tasks::{GUEST, KEY_MAPS};
use super::to_manager::{send_input, Manager};
use crate::layout;

/// A distribution's apps give no tree of what is in their windows.
struct NoTrees;

impl TaskTrees for NoTrees {
    fn starts(&self) -> Box<dyn ServiceStarts> {
        Box::new(NoStarts)
    }

    fn watch(&self, _task_id: i32) -> Result<Box<dyn TreeWatch>, String> {
        Err("a Linux app gives no tree of its window".to_owned())
    }
}

/// Nor do they say of any shortcut for the Dock's menu.
struct NoShortcuts;

impl DockShortcuts for NoShortcuts {
    fn listed(&self, _bundle: &Path) -> Vec<DockShortcut> {
        Vec::new()
    }

    fn start(&self, id: &str) -> Result<(), String> {
        Err(format!("a Linux app has no shortcut {id}"))
    }
}

/// Has the windows of the app `app` until its last one closes. The user's state is in `state`.
pub fn run(state: &Path, app: String, arguments: &[String]) -> Result<(), String> {
    program_names::set(APP_WINDOW_NAMES);
    // The window layer keeps the name for as long as the program runs.
    let pictures: &'static str = Box::leak(value(arguments, PICTURES_ARGUMENT)?.into_boxed_str());
    let (input, dragged) = (names::input(state), names::drags(state));
    let places = PlacesIn {
        dir: layout::app_windows(state),
        apps: &GUEST.apps,
    };
    // No window of a distribution's is taken over by another task, so each is its own.
    hear_drags(Arc::new(Over::new(names::drags(state), WindowTasks::new())));
    run_window_host(MacHostRun {
        connector: Box::new(Manager(names::hosts(state))),
        attach: Attach {
            package_name: app,
            process_id: std::process::id(),
            launch: false,
            shortcut_id: String::new(),
        },
        build: "dsl-app-window",
        surface_service: pictures,
        guest: HostGuest {
            model: &GUEST.display,
            name: GUEST.name,
            window_opened: || {},
            guest_model: &GUEST,
            // No dialog of a distribution's system is about no app.
            product_icon: &[],
        },
        records: Some(Arc::new(places)),
        serve_input: Box::new(move |events, tasks| {
            send_input(&input, events, &tasks);
        }),
        // What is dropped is heard of as every drag is.
        open_files: Box::new(|dropped| while dropped.recv().is_ok() {}),
        ask_drags: Box::new(move |left, tasks, _start| {
            while let Ok(out) = left.recv() {
                let window = out.task_id;
                if let Some(found) = drags::find(&dragged, tasks.drag_out(out)) {
                    start_desktop_drag(window, found);
                }
            }
        }),
        key_maps: None,
        key_map_model: &KEY_MAPS,
        listen_to_pads: Box::new(|| {}),
        trees: Arc::new(NoTrees),
        node_role: |_| Role::Text,
        dock_shortcuts: Box::new(NoShortcuts),
    })
}
