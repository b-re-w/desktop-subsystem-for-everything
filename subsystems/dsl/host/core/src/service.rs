//! The service's answers to DSL's own programs, in the core's local API: how the guest is, to
//! stop it, every change of it, a shell in it, and the distributions' ports at the host's
//! `localhost`.
//!
//! The service lives as long as the guest it runs, so nothing of DSL is left in the computer's
//! memory while DSL is stopped. Whoever wants DSL starts the service ([`crate::starting`]).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dsl_base_protocol::types::OpenShell;
use dsx_protocol::host_api::types::{
    self, envelope::Body, request, response, Done, Envelope, Error, ErrorCode, Request, Response,
    Role,
};
use dsx_protocol::host_api::{decode, local_hello, send, service_accept};
use dsx_transport::accept_wait::{Held, Release};
use dsx_transport::{Connection, Listener, TransportError};

use crate::ports::Ports;
use crate::power::Power;
use crate::session::Session;
use crate::{choosing, shells};

/// How long a program that connected may take for its first message.
const HANDSHAKE: Duration = Duration::from_secs(5);

/// The build this program names itself by.
pub fn build() -> String {
    format!("dsl-hostd {}", env!("CARGO_PKG_VERSION"))
}

/// Answers every program that connects to `listener`, each on a thread that sleeps until it says
/// something. `stop` shuts the guest down.
pub fn serve(
    mut listener: impl Listener,
    session: &Arc<Session>,
    power: &Arc<Power>,
    state: &Path,
    ports: &Arc<Ports>,
    stop: &Arc<dyn Fn() + Send + Sync>,
) {
    let held = Held::new();
    loop {
        let mark = held.mark();
        match listener.accept(None) {
            Ok(connection) => {
                let (session, power) = (Arc::clone(session), Arc::clone(power));
                let (ports, stop, hold) = (Arc::clone(ports), Arc::clone(stop), held.hold());
                let state = state.to_owned();
                let answering = std::thread::Builder::new()
                    .name("dsl-host-api".into())
                    .spawn(move || {
                        let _hold = hold;
                        // A program that leaves is no failure of the service's.
                        let _ = answer(connection, &session, &power, &state, &ports, &*stop);
                    });
                if let Err(why) = answering {
                    eprintln!("dsl-hostd: a program could not be answered: {why}");
                }
            }
            Err(TransportError::Closed) => return,
            Err(why) => {
                eprintln!("dsl-hostd: a program could not connect: {why}");
                // The host has no room for more connections until one of them ends.
                if !matches!(held.wait_for_release(mark), Release::Released) {
                    return;
                }
            }
        }
    }
}

/// Answers one program until it leaves.
fn answer(
    mut connection: Box<dyn Connection>,
    session: &Session,
    power: &Power,
    state: &Path,
    ports: &Ports,
    stop: &(dyn Fn() + Send + Sync),
) -> Result<(), TransportError> {
    let hello = local_hello(Role::Service, &build());
    if let Err(why) = service_accept(&mut *connection, &hello, HANDSHAKE) {
        eprintln!("dsl-hostd: a program was refused: {why}");
        return Ok(());
    }
    loop {
        let frame = connection.recv(None)?;
        let Ok(Envelope {
            body: Some(Body::Request(Request { id, body })),
        }) = decode(&frame)
        else {
            eprintln!("dsl-hostd: a program sent something else than a request");
            return Ok(());
        };
        let status = || response::Body::Status(session.status().to_wire());
        let (mut watch, mut shell, mut ports_watch) = (None, None, None);
        let body = match body {
            // Whoever reached the service has a guest that runs.
            Some(request::Body::GetStatus(_) | request::Body::StartSession(_)) => status(),
            Some(request::Body::StopSession(_)) => {
                stop();
                status()
            }
            Some(request::Body::WatchStatus(_)) => {
                watch = connection.try_clone_sender();
                match watch {
                    Some(_) => response::Body::Done(Done {}),
                    None => error(ErrorCode::Unavailable, "this connection takes no watch"),
                }
            }
            Some(request::Body::OpenShell(asked)) => match open_in_default(asked, power, state) {
                Ok(opened) => {
                    shell = Some(opened);
                    response::Body::Done(Done {})
                }
                Err(why) => error(ErrorCode::Unavailable, &why),
            },
            Some(request::Body::SetGuestPort(asked)) => match ports.set(&asked) {
                Ok(()) => response::Body::Done(Done {}),
                Err(why) => error(ErrorCode::InvalidSetting, &why),
            },
            Some(request::Body::WatchGuestPorts(_)) => {
                ports_watch = connection.try_clone_sender();
                match ports_watch {
                    Some(_) => response::Body::Done(Done {}),
                    None => error(ErrorCode::Unavailable, "this connection takes no watch"),
                }
            }
            _ => error(
                ErrorCode::UnknownRequest,
                "DSL's service does not know this request",
            ),
        };
        let answer = Response {
            id,
            body: Some(body),
        };
        send(&mut *connection, Body::Response(answer))?;
        if let Some(shell) = shell {
            return shells::pass(connection, shell);
        }
        if let Some(watch) = watch {
            session.watch(watch)?;
        }
        if let Some(watch) = ports_watch {
            let number = ports.watch(watch)?;
            // The connection is for them alone from here on, until the program leaves.
            while connection.recv(None).is_ok() {}
            ports.unwatch(number);
            return Ok(());
        }
    }
}

/// The core's local API knows of no distributions: a shell that is asked for with it opens in the
/// default one.
fn open_in_default(
    asked: types::OpenShell,
    power: &Power,
    state: &Path,
) -> Result<Box<dyn Connection>, String> {
    power.shell(OpenShell {
        distribution: choosing::named(state, None)?,
        // One line already, as the user's shell takes it.
        command: asked.command.join(" "),
        rows: asked.rows,
        cols: asked.cols,
        pty: asked.pty,
        folder: asked.folder,
        folder_or_home: asked.folder_or_home,
        ..OpenShell::default()
    })
}

fn error(code: ErrorCode, detail: &str) -> response::Body {
    response::Body::Error(Error {
        code: code as i32,
        detail: detail.to_owned(),
    })
}
