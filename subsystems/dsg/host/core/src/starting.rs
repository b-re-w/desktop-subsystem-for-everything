//! Reaching DSG's service, and starting it for the first shell. Nothing here asks again after a time: the
//! service says when it takes requests, or why it ended.

use std::path::Path;
use std::time::Duration;

use dsx_process::background::{launch, Launch};
use dsx_process::link_listener::{connect, Carries, LinkListener};
use dsx_process::shell_client;
use dsx_process::terminal::ShellSpec;
use dsx_protocol::host_api::types::{envelope::Body, request, response, Request, Role};
use dsx_protocol::host_api::{client_connect, decode, local_hello, send};
use dsx_transport::{Connection, Listener, TransportError};

use crate::places;

/// How long the service that runs may take for an exchange that waits for nothing.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// How long a new process may take until it says that it is there.
const PROCESS_START: Duration = Duration::from_secs(30);

/// Opens a shell of the guest, starting DSG when it does not run.
pub fn shell(
    state: &Path,
    programs: &Path,
    spec: &ShellSpec,
) -> Result<Box<dyn Connection>, String> {
    // The service that was started for this stays until its shell is open.
    let mut _started = None;
    loop {
        let mut service = match connect(&places::place(state, places::SERVICE)) {
            Ok(service) => service,
            Err(_) => {
                _started = Some(start(state, programs)?);
                connect(&places::place(state, places::SERVICE))
                    .map_err(|why| format!("DSG's service cannot be reached: {why}"))?
            }
        };
        match ask(&mut *service, shell_client::open(spec))? {
            Some(response::Body::Done(_)) => return Ok(service),
            Some(response::Body::Error(why)) => return Err(why.detail),
            Some(_) => return Err("DSG's service gave an answer to something else".to_owned()),
            // It was about to end with its last shell. Its place is free then.
            None => {}
        }
    }
}

/// Sends one request and gives its answer. `None` when the service ends instead.
fn ask(
    service: &mut dyn Connection,
    body: request::Body,
) -> Result<Option<response::Body>, String> {
    use dsx_protocol::host_api::HandshakeError;

    let hello = local_hello(Role::Client, env!("CARGO_PKG_VERSION"));
    match client_connect(service, &hello, HANDSHAKE) {
        Ok(_) => {}
        Err(HandshakeError::Transport(TransportError::Closed)) => return Ok(None),
        Err(why) => return Err(format!("the DSG that runs is of another version: {why}")),
    }
    let request = Request {
        id: 1,
        body: Some(body),
    };
    match send(service, Body::Request(request)).and_then(|()| service.recv(None)) {
        Ok(frame) => match decode(&frame).map_err(|why| why.to_string())?.body {
            Some(Body::Response(response)) => Ok(response.body),
            _ => Err("DSG's service gave no answer".to_owned()),
        },
        Err(TransportError::Closed) => Ok(None),
        Err(why) => Err(format!("DSG's service was lost: {why}")),
    }
}

/// Starts the service, and waits until it takes requests or says why not. Gives the connection over which
/// it said so, which it counts as a shell.
fn start(state: &Path, programs: &Path) -> Result<Box<dyn Connection>, String> {
    places::make_folders(state).map_err(|why| format!("{}: {why}", state.display()))?;
    let program = programs.join(format!("dsg-hostd{}", std::env::consts::EXE_SUFFIX));
    let program = std::path::absolute(program).map_err(|why| why.to_string())?;
    // A place of this start alone: two terminals may open at once.
    let told = places::place(state, &format!("{}-{}", places::TOLD, std::process::id()));
    let mut listener =
        LinkListener::bind(&told, Carries::Frames, None).map_err(|why| format!("{told}: {why}"))?;
    let text = (state.to_str()).ok_or("DSG's state is in a folder whose name is not text")?;
    launch(&Launch {
        program: &program,
        arguments: ["--state", text, "--tell", &told].map(str::to_owned).into(),
        description: "DSG",
    })
    .map_err(|why| format!("{} did not start: {why}", program.display()))?;
    let died = |_| "DSG's service ended as it started".to_owned();
    let mut service = listener.accept(Some(PROCESS_START)).map_err(died)?;
    let why = service.recv(None).map_err(died)?;
    match why.is_empty() {
        true => Ok(service),
        false => Err(String::from_utf8_lossy(&why).into_owned()),
    }
}

/// The service's side: tells whoever started it that it takes requests, or why it ends. Gives the
/// connection to them, or `None` when they left meanwhile.
pub fn tell(place: &str, how: Result<(), &str>) -> Option<Box<dyn Connection>> {
    let mut starter = connect(place).ok()?;
    let told = starter.send(how.err().unwrap_or_default().as_bytes());
    told.ok().map(|()| starter)
}
