//! The service's answers to DSL's own programs, in the core's local API: how the guest is, to
//! stop it, every change of it, and a shell in it.
//!
//! The service lives as long as the guest it runs, so nothing of DSL is left in the computer's
//! memory while DSL is stopped. Whoever wants DSL starts the service ([`crate::starting`]).

use std::sync::Arc;
use std::time::Duration;

use dsx_protocol::host_api::types::{
    envelope::Body, request, response, Done, Envelope, Error, ErrorCode, Request, Response, Role,
};
use dsx_protocol::host_api::{decode, local_hello, send, service_accept};
use dsx_transport::accept_wait::{Held, Release};
use dsx_transport::{Connection, Listener, TransportError};

use crate::looking::Looking;
use crate::session::Session;
use crate::shells::{self, Shells};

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
    shells: &Arc<Shells>,
    looking: &Arc<Looking>,
    stop: &Arc<dyn Fn() + Send + Sync>,
) {
    let held = Held::new();
    loop {
        let mark = held.mark();
        match listener.accept(None) {
            Ok(connection) => {
                let (session, shells) = (Arc::clone(session), Arc::clone(shells));
                let (looking, stop) = (Arc::clone(looking), Arc::clone(stop));
                let hold = held.hold();
                let answering = std::thread::Builder::new()
                    .name("dsl-host-api".into())
                    .spawn(move || {
                        let _hold = hold;
                        // A program that leaves is no failure of the service's.
                        let _ = answer(connection, &session, &shells, &looking, &*stop);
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
    shells: &Shells,
    looking: &Looking,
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
        let (mut watch, mut shell) = (None, None);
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
            Some(request::Body::OpenShell(asked)) => {
                // From before it opens: one that ends meanwhile was not the last.
                let looks = looking.shell();
                match shells.open(asked) {
                    Ok(opened) => {
                        shell = Some((opened, looks));
                        response::Body::Done(Done {})
                    }
                    Err(why) => error(ErrorCode::Unavailable, &why),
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
        if let Some((shell, _looks)) = shell {
            return shells::pass(connection, shell);
        }
        if let Some(watch) = watch {
            session.watch(watch)?;
        }
    }
}

fn error(code: ErrorCode, detail: &str) -> response::Body {
    response::Body::Error(Error {
        code: code as i32,
        detail: detail.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looking::tests::counting;
    use dsl_base_protocol::Body as Told;
    use dsx_protocol::host_api::client_connect;
    use dsx_protocol::host_api::types::OpenShell;
    use dsx_transport::memory::connection_pair;
    use std::sync::atomic::Ordering;

    #[test]
    fn l_nfr1_a_shell_counts_from_when_it_is_asked_for_until_it_ends() {
        let session = Arc::new(Session::new(&["a".into()]));
        session.up("a");
        let shells = Arc::new(Shells::new(Arc::clone(&session), "a".into()));
        let (service, mut init) = connection_pair();
        shells.guest_is_there(service.try_clone_sender());
        let (looking, asked) = counting();
        // A terminal asks for a shell: its side, whoever answers it, and the shell's number.
        let mut ask = || {
            let (mut terminal, ours) = connection_pair();
            let (session, shells) = (Arc::clone(&session), Arc::clone(&shells));
            let looking = Arc::clone(&looking);
            let answering = std::thread::spawn(move || {
                let _ = answer(Box::new(ours), &session, &shells, &looking, &|| ());
            });
            let hello = local_hello(Role::Client, "test");
            client_connect(&mut terminal, &hello, HANDSHAKE).unwrap();
            let open = Request {
                id: 1,
                body: Some(request::Body::OpenShell(OpenShell::default())),
            };
            send(&mut terminal, Body::Request(open)).unwrap();
            let Ok(Told::OpenShell(told)) = dsl_base_protocol::decode(&init.recv(None).unwrap())
            else {
                panic!("the guest was asked for something else");
            };
            (terminal, answering, told.shell)
        };
        let (mut first, first_answers, number) = ask();
        let (ours, _first_shell) = connection_pair();
        shells.opened(number, Ok(Box::new(ours)));
        first.recv(None).unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 0, "a shell is open");

        // The first ends while another opens.
        let (mut second, second_answers, number) = ask();
        first.close();
        first_answers.join().unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 0, "a shell opens");
        // One that did not open is over as well.
        shells.opened(number, Err("no room".into()));
        second.recv(None).unwrap();
        second.close();
        second_answers.join().unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }
}
