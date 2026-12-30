//! The way of a program that has an app's windows to the window manager, on any host.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use dsx_process::link_listener::connect;
use dsx_transport::{Connection, Connector, TransportError};
use dsx_window::compositor::window_tasks::WindowTasks;
use dsx_window::input::InputEvent;

use super::input_link;

/// Reaches the window manager.
pub struct Manager(pub String);

impl Connector for Manager {
    fn connect(&mut self, _timeout: Duration) -> Result<Box<dyn Connection>, TransportError> {
        Ok(connect(&self.0)?)
    }
}

/// Sends what the user does to the window manager. What cannot be sent is dropped: nobody wants
/// a press delivered long after it happened.
pub fn send_input(place: &str, events: Receiver<InputEvent>, tasks: &WindowTasks) {
    let mut link: Option<Box<dyn Connection>> = None;
    while let Ok(event) = events.recv() {
        let Some(frame) = input_link::encode(&tasks.input(event)) else {
            continue;
        };
        if link.as_mut().is_some_and(|link| link.send(&frame).is_ok()) {
            continue;
        }
        // The first, or the window manager is another since.
        link = connect(place).ok();
        if link.as_mut().is_some_and(|link| link.send(&frame).is_err()) {
            link = None;
        }
    }
}
