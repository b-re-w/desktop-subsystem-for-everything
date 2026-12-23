//! The connection of the guest's first program, `dsl-init`, to the service: which distributions
//! are up. It is the first thing the guest does, so it also says that the kernel started.

use std::sync::Arc;

use dsl_base_protocol::{check, decode, Body, LINK};
use dsx_process::link_listener::LinkListener;
use dsx_transport::Listener;

use crate::channels::{self, Caller};
use crate::session::Session;
use crate::shells::Shells;

/// The place the first program connects to, before the guest starts.
pub struct Control(LinkListener);

impl Control {
    /// The name and the place of the link for the kernel's program.
    pub fn link(state: &std::path::Path) -> (String, String) {
        (LINK.to_owned(), channels::link(state, LINK))
    }

    pub fn listen(state: &std::path::Path) -> Result<Control, String> {
        let (_, place) = Control::link(state);
        channels::bind(&place, Caller::Guest).map(Control)
    }

    /// Follows the guest on a thread that sleeps until it says something. `started` is called
    /// once, when the first program is there, or with what is wrong with it.
    pub fn follow(
        mut self,
        session: Arc<Session>,
        shells: Arc<Shells>,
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
            while let Ok(frame) = guest.recv(None) {
                match decode(&frame) {
                    Ok(Body::DistributionUp(up)) => session.up(&up.id),
                    Ok(Body::DistributionEnded(ended)) => session.ended(&ended.id, &ended.failure),
                    Ok(Body::ShellNotOpened(shell)) => {
                        shells.opened(shell.shell, Err(shell.failure));
                    }
                    Ok(Body::Hello(_) | Body::ShellOpened(_) | Body::OpenShell(_)) => {}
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
