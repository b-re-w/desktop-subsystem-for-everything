//! The connection of the guest's first program, `dsl-init`, to the service: which distributions
//! are up. It is the first thing the guest does, so it also says that the kernel started.

use std::sync::Arc;

use dsl_base_protocol::{check, decode, Body, LINK};
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_transport::Listener;

use crate::session::Session;

/// The place the first program connects to, before the guest starts.
pub struct Control(LinkListener);

impl Control {
    /// The name and the place of the link for the kernel's program.
    pub fn link(state: &std::path::Path) -> (String, String) {
        (LINK.to_owned(), crate::channels::link(state, LINK))
    }

    pub fn listen(state: &std::path::Path) -> Result<Control, String> {
        let (_, place) = Control::link(state);
        LinkListener::bind(&place, Carries::Frames)
            .map(Control)
            .map_err(|why| format!("{place}: {why}"))
    }

    /// Follows the guest on a thread that sleeps until it says something. `started` is called
    /// once, when the first program is there, or with what is wrong with it.
    pub fn follow(
        mut self,
        session: Arc<Session>,
        started: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> std::io::Result<()> {
        let run = move || {
            let Ok(mut guest) = self.0.accept(None) else {
                return;
            };
            let hello = guest.recv(None).ok().and_then(|frame| decode(&frame).ok());
            // The guest has one first program.
            drop(self);
            started(match hello {
                Some(Body::Hello(hello)) => check(&hello),
                _ => Err("the guest's first program did not say what it is".to_owned()),
            });
            while let Ok(frame) = guest.recv(None) {
                match decode(&frame) {
                    Ok(Body::DistributionUp(up)) => session.up(&up.id),
                    Ok(Body::DistributionEnded(ended)) => session.ended(&ended.id, &ended.failure),
                    Ok(Body::Hello(_)) => {}
                    Err(why) => eprintln!("dsl-hostd: the guest's first program: {why}"),
                }
            }
        };
        std::thread::Builder::new()
            .name("dsl-control".into())
            .spawn(run)
            .map(drop)
    }
}
