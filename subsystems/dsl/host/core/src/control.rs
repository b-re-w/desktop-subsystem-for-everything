//! The connection of the guest's first program, `dsl-init`, to the service: which distributions
//! are up. It is the first thing the guest does, so it also says that the kernel started.

use std::sync::Arc;

use dsl_base_protocol::types::HostIdle;
use dsl_base_protocol::{check, decode, Body, LINK};
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_transport::Listener;

use crate::channels::{self, Caller};
use crate::idle;
use crate::session::Session;
use crate::shells::Shells;

/// Tells the guest when nobody uses the host, and when somebody does again: the distributions'
/// own jobs start in between.
fn tell_idle(shells: &Arc<Shells>) {
    let shells = Arc::clone(shells);
    let tell = move |idle| {
        // A guest that is gone has no jobs.
        shells.tell_guest(Body::HostIdle(HostIdle { idle }));
    };
    if let Err(why) = idle::listen(tell) {
        eprintln!("dsl-hostd: the host does not say when it is idle: {why}");
    }
}

/// The place the first program connects to, before the guest starts.
pub struct Control(LinkListener);

impl Control {
    /// The name and the place of the link for the kernel's program.
    pub fn link(state: &std::path::Path) -> (String, String) {
        (LINK.to_owned(), channels::link(state, LINK))
    }

    pub fn listen(state: &std::path::Path) -> Result<Control, String> {
        let (_, place) = Control::link(state);
        channels::bind(&place, Carries::Frames, Caller::Guest).map(Control)
    }

    /// Follows the guest on a thread that sleeps until it says something. `started` is called
    /// once, when the first program is there, or with what is wrong with it. `told` is what that
    /// program is told first.
    pub fn follow(
        mut self,
        session: Arc<Session>,
        shells: Arc<Shells>,
        told: Vec<Body>,
        started: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> std::io::Result<()> {
        let run = move || {
            let Ok(mut guest) = self.0.accept(None) else {
                return;
            };
            let hello = guest.recv(None).ok().and_then(|frame| decode(&frame).ok());
            // The guest has one first program.
            drop(self);
            shells.guest_is_there(guest.try_clone_sender());
            started(match hello {
                Some(Body::Hello(hello)) => check(&hello),
                _ => Err("the guest's first program did not say what it is".to_owned()),
            });
            for body in told {
                shells.tell_guest(body);
            }
            tell_idle(&shells);
            while let Ok(frame) = guest.recv(None) {
                match decode(&frame) {
                    Ok(Body::DistributionUp(up)) => session.up(&up.id),
                    Ok(Body::DistributionEnded(ended)) => session.ended(&ended.id, &ended.failure),
                    Ok(Body::ShellNotOpened(shell)) => {
                        shells.opened(shell.shell, Err(shell.failure));
                    }
                    Ok(
                        Body::Hello(_)
                        | Body::ShellOpened(_)
                        | Body::OpenShell(_)
                        | Body::HostIdle(_)
                        | Body::WindowsPrograms(_),
                    ) => {}
                    Err(why) => eprintln!("dsl-hostd: the guest's first program: {why}"),
                }
            }
            shells.guest_is_gone();
        };
        std::thread::Builder::new()
            .name("dsl-control".into())
            .spawn(run)
            .map(drop)
    }
}
