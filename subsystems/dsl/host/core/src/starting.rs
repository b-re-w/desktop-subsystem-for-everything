//! Reaching DSL's service, and starting it for a program that needs DSL.
//!
//! [`ensure`] is the one way DSL starts: `dsl start`, `dsl shell` and the entries of the host's
//! start menu use it. The service then lives as long as the guest runs, whoever started it.
//! Nothing here asks again after a time: the service says when it takes requests, or why it ended.

use std::path::Path;
use std::time::Duration;

use dsx_process::link_listener::{connect, Carries};
use dsx_protocol::host_api::types::{
    envelope::Body, request, response, GetStatus, GuestPort, Request, Role, SetGuestPort,
    StopSession, WatchGuestPorts, WatchStatus,
};
use dsx_protocol::host_api::{client_connect, decode, local_hello, send, HandshakeError};
use dsx_transport::{Connection, Listener, TransportError};

use crate::channels::Caller;
use crate::lock::Lock;
use crate::session::Status;
use crate::{channels, layout, updating};

#[cfg(target_os = "linux")]
#[path = "launch.linux.rs"]
mod launch;
#[cfg(target_os = "macos")]
#[path = "launch.macos.rs"]
mod launch;
#[cfg(windows)]
#[path = "launch.mingw.rs"]
mod launch;

/// How long the service that runs may take for the first exchange.
const HANDSHAKE: Duration = Duration::from_secs(5);

/// How long a new process may take until it says that it is there. How long the guest then takes
/// is not counted: the service answers, or ends.
const PROCESS_START: Duration = Duration::from_secs(30);

/// A connection to the service, which runs.
pub struct Service {
    connection: Box<dyn Connection>,
    last: u64,
}

/// What ended an exchange with the service.
enum Over {
    /// The service ended.
    Ended,
    Failed(String),
}

impl From<TransportError> for Over {
    fn from(why: TransportError) -> Over {
        match why {
            TransportError::Closed => Over::Ended,
            why => Over::Failed(format!("DSL's service: {why}")),
        }
    }
}

impl Service {
    /// The service that keeps its state in `state`, or `None` when it does not run.
    pub fn connect(state: &Path) -> Result<Option<Service>, String> {
        let Ok(mut connection) = connect(&channels::place(state, channels::SERVICE)) else {
            return Ok(None);
        };
        let hello = local_hello(Role::Client, concat!("dsl ", env!("CARGO_PKG_VERSION")));
        match client_connect(&mut *connection, &hello, HANDSHAKE) {
            Ok(_) => Ok(Some(Service {
                connection,
                last: 0,
            })),
            // It ended meanwhile.
            Err(HandshakeError::Transport(TransportError::Closed)) => Ok(None),
            Err(HandshakeError::Rejected { detail, .. }) => {
                Err(format!("the DSL that runs is of another version: {detail}"))
            }
            Err(HandshakeError::Transport(why)) => Err(format!("DSL's service: {why}")),
            Err(HandshakeError::Malformed(why)) => Err(format!("DSL's service: {why}")),
        }
    }

    fn ask(&mut self, what: request::Body) -> Result<response::Body, Over> {
        self.last += 1;
        let request = Request {
            id: self.last,
            body: Some(what),
        };
        send(&mut *self.connection, Body::Request(request))?;
        loop {
            match self.next()? {
                Body::Response(answer) if answer.id == self.last => match answer.body {
                    Some(response::Body::Error(why)) => return Err(Over::Failed(why.detail)),
                    Some(body) => return Ok(body),
                    None => return Err(Over::Failed("DSL's service gave no answer".into())),
                },
                _ => {}
            }
        }
    }

    fn next(&mut self) -> Result<Body, Over> {
        let frame = self.connection.recv(None)?;
        decode(&frame)
            .map_err(|why| Over::Failed(format!("DSL's service: {why}")))?
            .body
            .ok_or_else(|| Over::Failed("DSL's service said nothing".into()))
    }

    fn state(&mut self, what: request::Body) -> Result<Status, Over> {
        match self.ask(what)? {
            response::Body::Status(now) => {
                Status::from_wire(now.state, now.last_reason, now.problem)
                    .ok_or_else(|| Over::Failed("DSL is in a state this program knows not".into()))
            }
            _ => Err(Over::Failed("DSL's service answered something else".into())),
        }
    }

    /// How the guest is; `None` when the service ended.
    pub fn status(&mut self) -> Result<Option<Status>, String> {
        ended(self.state(request::Body::GetStatus(GetStatus {})))
    }

    /// Opens or closes a port of a distribution at the host's localhost, at once and from then on.
    pub fn set_port(&mut self, set: SetGuestPort) -> Result<(), String> {
        match self.ask(request::Body::SetGuestPort(set)) {
            Ok(response::Body::Done(_)) => Ok(()),
            Ok(_) => Err("DSL's service answered something else".to_owned()),
            Err(Over::Ended) => Err("DSL ended before the port was changed".to_owned()),
            Err(Over::Failed(why)) => Err(why),
        }
    }

    /// Gives the distributions' ports from now on. The connection is for them alone, so this is
    /// used up.
    pub fn watch_ports(mut self) -> Result<PortsWatch, String> {
        ended(self.ask(request::Body::WatchGuestPorts(WatchGuestPorts {})))?;
        Ok(PortsWatch(self))
    }

    /// Shuts the guest down. [`Service::watch`] says when it is.
    pub fn stop(&mut self) -> Result<(), String> {
        ended(self.state(request::Body::StopSession(StopSession {}))).map(drop)
    }

    /// Sleeps until `enough` says so of the guest's status, which it is told now and at every
    /// change, and gives that status; `None` when the service ended before.
    pub fn watch(&mut self, enough: impl Fn(&Status) -> bool) -> Result<Option<Status>, String> {
        ended(self.watched(enough))
    }

    fn watched(&mut self, enough: impl Fn(&Status) -> bool) -> Result<Status, Over> {
        self.ask(request::Body::WatchStatus(WatchStatus {}))?;
        loop {
            if let Body::StatusChange(now) = self.next()? {
                let status = Status::from_wire(now.state, now.last_reason, now.problem);
                if let Some(status) = status.filter(&enough) {
                    return Ok(status);
                }
            }
        }
    }
}

/// Every port of the distributions: the first one now, and another each time one changed, until
/// the service ends.
pub struct PortsWatch(Service);

impl Iterator for PortsWatch {
    type Item = Vec<GuestPort>;

    fn next(&mut self) -> Option<Vec<GuestPort>> {
        loop {
            if let Body::GuestPorts(told) = self.0.next().ok()? {
                return Some(told.ports);
            }
        }
    }
}

/// `None` for a service that ended.
fn ended<T>(result: Result<T, Over>) -> Result<Option<T>, String> {
    match result {
        Ok(done) => Ok(Some(done)),
        Err(Over::Ended) => Ok(None),
        Err(Over::Failed(why)) => Err(why),
    }
}

/// How the host starts the service's program: beside its other programs, so that it lives on
/// when whoever asked for it ends.
struct Launch<'a> {
    program: &'a Path,
    arguments: Vec<String>,
    /// The folder of the user's state, for what the host reads the service's settings from.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    state: &'a Path,
}

/// Makes sure that DSL runs, and returns once its service and every part of it take connections;
/// or says why DSL did not start. `programs` is the folder with `dsl-hostd`, or `None` for the
/// one this program is in.
///
/// A service that is started for this has the distribution `first` start with it, which may still
/// be starting then. One that ran already is asked for a distribution by itself
/// ([`crate::integration::opener::start`]).
pub fn ensure(state: &Path, programs: Option<&Path>, first: &str) -> Result<Service, String> {
    let state = std::path::absolute(state).map_err(|why| why.to_string())?;
    let at = |path: &Path, why: std::io::Error| format!("{}: {why}", path.display());
    channels::make_folders(&state)
        .and_then(|()| layout::make_folder(&state))
        .map_err(|why| at(&state, why))?;
    let one_starts = layout::starting(&state);
    loop {
        if let Some(mut service) = Service::connect(&state)? {
            match service.status()? {
                Some(now) if !now.is_over() => return Ok(service),
                // It is about to end, and says so by closing.
                Some(_) => drop(service.watch(|_| false)?),
                None => {}
            }
        }
        // Of several programs that need DSL at once, one starts it and the others find it.
        let alone = Lock::wait(&one_starts).map_err(|why| at(&one_starts, why))?;
        if let Some(service) = Service::connect(&state)? {
            drop((alone, service));
            continue;
        }
        start(&state, programs, ["--start", first])?;
        return Service::connect(&state)?.ok_or_else(|| last_end(&state));
    }
}

/// Starts the service for nothing but to write the distribution `id` to a tarball, which comes over the
/// connection that this returns. `None` when it runs already, and can be asked.
pub fn export(state: &Path, id: &str) -> Result<Option<Box<dyn Connection>>, String> {
    let state = std::path::absolute(state).map_err(|why| why.to_string())?;
    let at = |path: &Path, why: std::io::Error| format!("{}: {why}", path.display());
    channels::make_folders(&state).map_err(|why| at(&state, why))?;
    let one_starts = layout::starting(&state);
    let _alone = Lock::wait(&one_starts).map_err(|why| at(&one_starts, why))?;
    if let Some(mut service) = Service::connect(&state)? {
        match service.status()? {
            Some(now) if !now.is_over() => return Ok(None),
            // It closes the connection as it ends.
            _ => drop(service.watch(|_| false)?),
        }
    }
    start(&state, None, ["--export", id]).map(Some)
}

/// Why the service last ended.
pub fn last_end(state: &Path) -> String {
    match std::fs::read_to_string(layout::ended(state)) {
        Ok(why) if !why.trim().is_empty() => why.trim().to_owned(),
        _ => "DSL has not run yet".to_owned(),
    }
}

/// Starts the service for `what`, and waits until it takes requests or says why not. Gives the
/// connection over which it said so.
fn start(
    state: &Path,
    programs: Option<&Path>,
    what: [&str; 2],
) -> Result<Box<dyn Connection>, String> {
    updating::check()?;
    let own;
    let programs = match programs {
        Some(programs) => programs,
        None => {
            own = std::env::current_exe().map_err(|why| why.to_string())?;
            own.parent().ok_or("this program is in no folder")?
        }
    };
    let program = programs.join(format!("dsl-hostd{}", std::env::consts::EXE_SUFFIX));
    let program = std::path::absolute(program).map_err(|why| why.to_string())?;
    let told = channels::place(state, channels::TOLD);
    let mut listener = channels::bind(&told, Carries::Frames, Caller::User)?;
    let text = state
        .to_str()
        .ok_or("DSL's state is in a folder whose name is not text")?;
    launch::launch(&Launch {
        program: &program,
        arguments: ["--state", text, "--tell", &told, what[0], what[1]]
            .map(str::to_owned)
            .into(),
        state,
    })
    .map_err(|why| format!("{} did not start: {why}", program.display()))?;
    let died = || {
        let log = layout::log(state);
        format!(
            "DSL's service ended as it started; {} may say why",
            log.display()
        )
    };
    let mut service = listener.accept(Some(PROCESS_START)).map_err(|_| died())?;
    let why = service.recv(None).map_err(|_| died())?;
    if why.is_empty() {
        Ok(service)
    } else {
        Err(String::from_utf8_lossy(&why).into_owned())
    }
}

/// The service's side: whoever started it, waiting to hear how that went.
pub struct Starter(Box<dyn Connection>);

impl Starter {
    pub fn at(place: &str) -> Result<Starter, String> {
        connect(place)
            .map(Starter)
            .map_err(|why| format!("whoever started this program is gone: {why}"))
    }

    /// The service takes connections, or ends for this reason.
    pub fn tell(mut self, how: Result<(), &str>) {
        Starter::say(&mut *self.0, how);
    }

    /// The same over its connection, which carries more after that.
    pub fn say(connection: &mut dyn Connection, how: Result<(), &str>) {
        // One that left meanwhile needs no answer.
        let _ = connection.send(how.err().unwrap_or_default().as_bytes());
    }

    pub fn connection(self) -> Box<dyn Connection> {
        self.0
    }
}

/// The service's last act: the host forgets the job it was.
pub fn over() {
    launch::over();
}
