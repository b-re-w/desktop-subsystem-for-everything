//! The program that has one app's windows. Every app has a process of its own, so one whose window hangs or crashes takes
//! no other's with it, and the taskbar has a button for each.

use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Duration;

use dsx_api::settings::PlacesIn;
use dsx_process::link_listener::connect;
use dsx_protocol::window_host::types::Attach;
use dsx_transport::{Connection, Connector, TransportError};
use dsx_window::accessibility::Role;
use dsx_window::app_window::host::{run_host, HostRun, UiLinks};
use dsx_window::app_window::splash::ProgramIcons;
use dsx_window::app_window::window::UiSetup;
use dsx_window::app_window::AppWindowLooks;
use dsx_window::compositor::fluent::read_theme;
use dsx_window::compositor::log::{note, use_log_names, CompositorLogger};
use dsx_window::compositor::present::WindowLooks;
use dsx_window::compositor::window_tasks::WindowTasks;
use dsx_window::input::InputEvent;
use dsx_window::ui_automation::TreeLooks;
use dsx_window::{input_link, scheduling};
use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

use super::model::{GUEST, KEY_MAPS};
use super::names::{self, APP_WINDOW_LOG, WINDOW_NAMES};

static LOOKS: AppWindowLooks = AppWindowLooks {
    window: &WindowLooks {
        names: &WINDOW_NAMES,
        model: &GUEST.display,
        dark_mode: || read_theme().dark,
    },
    tree: &TreeLooks {
        // The guest gives no tree of its windows.
        role: |_| Role::Text,
        framework: "DSW",
        description: "DSW",
        toast_activity: "dsw.toast",
        announcement_activity: "dsw.announcement",
        names: &WINDOW_NAMES,
    },
    // The program holds no app's icon: it is told the app's.
    icons: ProgramIcons {
        splash: 0,
        caption: 0,
    },
    guest: &GUEST,
    product_icon: || None,
    dialog_item: "Thisisthepy.DSW.SystemDialog",
};

/// Reaches the window manager.
struct Manager(String);

impl Connector for Manager {
    fn connect(&mut self, _timeout: Duration) -> Result<Box<dyn Connection>, TransportError> {
        Ok(connect(&self.0)?)
    }
}

/// Sends what the user does to the window manager. What cannot be sent is dropped: nobody wants a press delivered long
/// after it happened.
fn send_input(place: &str, events: Receiver<InputEvent>, tasks: &WindowTasks) {
    scheduling::raise_this_thread();
    let mut link = connect(place).ok();
    while let Ok(event) = events.recv() {
        let Some(frame) = input_link::encode(&tasks.input(event)) else {
            continue;
        };
        // The window manager ends with its guest, and this program with it: there is no other one to find.
        link = link.and_then(|mut link| {
            let is_sent = link.send(&frame).is_ok();
            is_sent.then_some(link)
        });
    }
}

/// Has the app's windows on a button of the taskbar of their own.
fn use_app_id(app: &str) -> Result<(), String> {
    let app = crate::wide(app);
    // SAFETY: a string that ends with a zero, read during the call.
    let done = unsafe { SetCurrentProcessExplicitAppUserModelID(app.as_ptr()) };
    match done < 0 {
        true => Err(format!("the taskbar does not know the app ({done:#x})")),
        false => Ok(()),
    }
}

/// Has the windows of the app `app` until its last one closes, for the window manager at `place`.
pub fn run(place: &str, app: String) -> Result<(), String> {
    use_log_names(&APP_WINDOW_LOG);
    let folder = dsw_system::kept::folder()?;
    let logger = CompositorLogger::open(folder.join("windows.log"));
    let logger = logger.ok().map(Arc::new);
    for done in [scheduling::raise_this_process(), use_app_id(&app)] {
        if let Err(why) = done {
            note(logger.as_deref(), &why);
        }
    }
    let input = names::input(place);
    let places = PlacesIn {
        dir: folder.join("app-windows"),
        apps: &GUEST.apps,
    };
    let package = app.clone();
    run_host(HostRun {
        connector: Box::new(Manager(names::hosts(place))),
        attach: Attach {
            package_name: app,
            process_id: std::process::id(),
            launch: false,
            shortcut_id: String::new(),
        },
        build: "dsw-app-window",
        guest: GUEST.name,
        names: &WINDOW_NAMES,
        logger: logger.clone(),
        serve_input: Box::new(move |events, tasks| send_input(&input, events, &tasks)),
        ui: Box::new(move |links: UiLinks| UiSetup {
            drags: None,
            report: links.report,
            input: links.input,
            surfaces: links.surfaces,
            presenters: links.presenters,
            logger,
            listing: Arc::default(),
            listed: None,
            first_window: None,
            trees: None,
            key_maps: None,
            key_map_model: &KEY_MAPS,
            looks: &LOOKS,
            give_back_minimized: dsx_base::heap::give_back,
            tasks: links.tasks,
            drops: None,
            package,
            places: Some(Arc::new(places)),
        }),
    })
}
