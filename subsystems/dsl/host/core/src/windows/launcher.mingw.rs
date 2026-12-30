//! Starts the program that has an app's windows: the app's own, which DSL's service names, as a child of the
//! process that all of the app's are children of. An app that has none opens in the program of every window,
//! and so does one whose service is not there to ask.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dsl_integration_protocol::{
    decode, encode, greet, Body, OpenWindow, WindowProgram, WindowStarted,
};
use dsx_apps::groups::{start_alone, start_window};
use dsx_process::link_listener::connect;
use dsx_transport::Connection;
use dsx_window::compositor::hosts::{HostLauncher, ProgramIcon};
use dsx_window::compositor::window_hosts::PACKAGE_ARGUMENT;

use super::names::STATE_ARGUMENT;
use super::tasks::App;
use crate::channels;
use crate::integration::{BUILD, ENTRIES};

/// The longest the service is waited for, which makes nothing for this. A connection that ends is an answer too.
const ANSWER: Duration = Duration::from_secs(10);

/// Starts each app's window program.
pub struct Launcher {
    /// The program of every window.
    pub program: PathBuf,
    pub state: PathBuf,
}

/// The connection to the service, while one window opens.
struct Asking(Box<dyn Connection>);

impl Asking {
    fn begin(state: &Path, app: &str) -> Result<(Asking, WindowProgram), String> {
        let said = |why: &dyn std::fmt::Display| format!("the service cannot be asked: {why}");
        let mut connection = connect(&channels::place(state, ENTRIES)).map_err(|why| said(&why))?;
        greet(&mut *connection, BUILD).map_err(|why| said(&why))?;
        let mut asking = Asking(connection);
        let asked = OpenWindow {
            request: 1,
            app: app.to_owned(),
        };
        match asking.ask(Body::OpenWindow(asked))? {
            Body::WindowProgram(given) if !given.program.is_empty() => Ok((asking, given)),
            Body::WindowProgram(given) => Err(given.why),
            _ => Err("the service answered something else".to_owned()),
        }
    }

    fn ask(&mut self, body: Body) -> Result<Body, String> {
        (self.0.send(&encode(body))).map_err(|why| why.to_string())?;
        let frame = (self.0.recv(Some(ANSWER))).map_err(|why| why.to_string())?;
        decode(&frame)?.ok_or_else(|| "the service said nothing".to_owned())
    }

    fn started(&mut self, process: u32) -> Result<(), String> {
        let started = WindowStarted {
            request: 1,
            process,
        };
        match self.ask(Body::WindowStarted(started))? {
            Body::Opened(opened) if opened.error.is_empty() => Ok(()),
            Body::Opened(opened) => Err(opened.error),
            _ => Err("the service answered something else".to_owned()),
        }
    }
}

impl HostLauncher<App> for Launcher {
    fn start(&mut self, package: &str, _app: Option<&App>) -> Result<(), String> {
        let say = |why: String| eprintln!("dsl-wm: {package}: {why}");
        let state = self.state.to_string_lossy();
        let arguments = [STATE_ARGUMENT, &*state, PACKAGE_ARGUMENT, package];
        let (mut asking, given) = match Asking::begin(&self.state, package) {
            Ok(asked) => asked,
            Err(why) => {
                say(format!(
                    "its window is of the program of every window: {why}"
                ));
                return start_alone(&self.program, &arguments).map(drop);
            }
        };
        let parent = match given.parent {
            0 => Err(&*given.why),
            parent => Ok(parent),
        };
        let own = start_window(Path::new(&given.program), &arguments, parent, &say);
        // Kept until the service opened it, so that its number is no other's.
        let process = own.or_else(|why| {
            say(why);
            start_alone(&self.program, &arguments)
        })?;
        if let Err(why) = asking.started(process.id()) {
            say(format!("its window is shown by itself: {why}"));
        }
        Ok(())
    }

    fn start_showing(&mut self, package: &str, app: Option<&App>) -> Result<ProgramIcon, String> {
        // The window is told the app's name and icon whichever program it is of.
        self.start(package, app).map(|()| ProgramIcon::Older)
    }

    // Its files change while it runs too, so its end leaves nothing to do.
    fn ended(&mut self, _package: &str, _app: Option<&App>) {}
    fn exited(&mut self, _package: &str) {}
}
