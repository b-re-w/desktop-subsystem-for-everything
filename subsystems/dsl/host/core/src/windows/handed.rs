//! How the service hands the distributions' connections to the window manager.
//!
//! The guest's kernel reaches the service's places alone, and the windows are another program's,
//! so that what crashes with them takes no distribution with it. The service gives that
//! program the connection itself, and is in the way of nothing said over it. How a connection goes from one
//! program to another is each host's. That program says whether a window is open, which keeps the guest from
//! letting go of what nothing uses.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use dsx_process::link_listener::{Carries, LinkListener};
use dsx_protocol::queue::Receiver;
use dsx_transport::{Closer, Connection, FrameSender, Listener, Stop, TransportError};

use crate::channels::{self, Caller};
use crate::looking::Looking;

#[cfg_attr(windows, path = "handed.mingw.rs")]
#[cfg_attr(target_os = "macos", path = "handed.macos.rs")]
mod host;

pub use host::*;

/// What a connection is, as one program hands it to the other.
#[cfg(windows)]
type Pipe = std::os::windows::io::OwnedHandle;
#[cfg(unix)]
type Pipe = std::os::unix::net::UnixStream;

/// How long the window manager may take to start, and to be gone once it said nothing more.
pub const STARTS: Duration = Duration::from_secs(30);
pub const ENDS: Duration = Duration::from_secs(10);

/// What the window manager says when the first window of a kernel's distributions opens, and when the
/// last one is gone. The kernel's name follows.
const OPEN: u8 = 1;
const NONE_OPEN: u8 = 0;

/// `is_open` of the distributions of `kernel`, as the window manager says it to the service.
pub fn windows_open(kernel: &str, is_open: bool) -> Vec<u8> {
    let first = if is_open { OPEN } else { NONE_OPEN };
    [&[first], kernel.as_bytes()].concat()
}

/// Counts the windows of the window manager at `link` as one that looks at each kernel's distributions,
/// while it has any of them. One that crashed has none.
fn follow(mut link: Box<dyn Connection>, looking: &Arc<Looking>) {
    let mut looks = BTreeMap::new();
    while let Ok(frame) = link.recv(None) {
        let Some((first, kernel)) = frame.split_first() else {
            continue;
        };
        let kernel = String::from_utf8_lossy(kernel).into_owned();
        if *first == OPEN {
            let opened = |kernel: &String| looking.windows(kernel);
            looks.entry(kernel).or_insert_with_key(opened);
        } else {
            looks.remove(&kernel);
        }
    }
}

/// A place for one start of the window manager alone, so that no other program of the user's is taken for
/// it, and who listens there.
pub fn own_place(state: &Path) -> Result<(String, LinkListener), String> {
    let mut name = [0u8; 16];
    getrandom::getrandom(&mut name).map_err(|why| format!("no name for its place: {why}"))?;
    let name = format!("window-manager.{:032x}", u128::from_ne_bytes(name));
    let place = channels::place(state, &name);
    let listener = channels::bind(&place, Carries::Frames, Caller::User)?;
    Ok((place, listener))
}

/// The way to say something at `link` and to close it, while what comes there is heard.
pub fn followed(
    link: Box<dyn Connection>,
    looking: &Arc<Looking>,
) -> Result<(Box<dyn FrameSender>, Closer), String> {
    let both = "its connection cannot be read and written at once";
    let sender = link.try_clone_sender().ok_or(both)?;
    let closer = link.closer().map_err(|why| why.to_string())?;
    let looking = Arc::clone(looking);
    std::thread::Builder::new()
        .name("dsl-windows-open".into())
        .spawn(move || follow(link, &looking))
        .map_err(|why| why.to_string())?;
    Ok((sender, closer))
}

/// A window manager that runs, as the service has it.
pub trait Shows: Sized {
    /// What is handed over, and for what.
    type What: Copy;
    type Given;

    fn start(state: &Path, stop: &Stop, looking: &Arc<Looking>) -> Result<Self, String>;
    fn hand(&mut self, what: Self::What, given: &Self::Given, kernel: &str) -> Result<(), String>;

    /// It takes nothing more: it is ending, as nothing was left to show, or it crashed.
    fn ended(self);
}

/// The way to the window manager, which is started when something comes for it and none runs.
pub struct HandsTo<P: Shows> {
    state: PathBuf,
    stop: Stop,
    looking: Arc<Looking>,
    manager: Mutex<Option<P>>,
}

impl<P: Shows> HandsTo<P> {
    pub fn new(state: &Path, looking: &Arc<Looking>) -> HandsTo<P> {
        HandsTo {
            state: state.to_owned(),
            stop: Stop::new(),
            looking: Arc::clone(looking),
            manager: Mutex::new(None),
        }
    }

    /// Ends what is under way; nothing is handed over from here on.
    pub fn stop(&self) {
        self.stop.stop();
    }

    /// What [`Hands::stop`] ends.
    pub fn over(&self) -> &Stop {
        &self.stop
    }

    /// Hands `given` over. `kernel` is its kernel's name where the place is that one's own.
    pub fn hand(&self, what: P::What, given: &P::Given, kernel: &str) -> Result<(), String> {
        let mut manager = self.manager.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mut runs) = manager.take() {
            if runs.hand(what, given, kernel).is_ok() {
                *manager = Some(runs);
                return Ok(());
            }
            runs.ended();
        }
        let mut started = P::start(&self.state, &self.stop, &self.looking)?;
        started.hand(what, given, kernel)?;
        *manager = Some(started);
        Ok(())
    }
}

/// DSL's file `name`, beside this program.
pub fn beside(name: &str) -> Result<PathBuf, String> {
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    Ok(own.with_file_name(name))
}

/// The connections that were handed to this process, as a listener gives them.
pub struct Handed {
    pipes: Mutex<Receiver<Pipe>>,
}

impl Handed {
    pub fn new(pipes: Receiver<Pipe>) -> Handed {
        Handed {
            pipes: Mutex::new(pipes),
        }
    }
}

impl Listener for Handed {
    fn accept(&mut self, timeout: Option<Duration>) -> Result<Box<dyn Connection>, TransportError> {
        let pipes = self.pipes.get_mut().unwrap_or_else(PoisonError::into_inner);
        let pipe = match timeout {
            None => pipes.recv().map_err(|_| TransportError::Closed)?,
            Some(timeout) => pipes.recv_timeout(timeout).map_err(|why| match why {
                std::sync::mpsc::RecvTimeoutError::Timeout => TransportError::Timeout,
                std::sync::mpsc::RecvTimeoutError::Disconnected => TransportError::Closed,
            })?,
        };
        Ok(host::connection(pipe)?)
    }

    fn closer(&self) -> Closer {
        (self.pipes.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .closer()
    }
}
