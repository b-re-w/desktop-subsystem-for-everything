//! The connection of the guest's first program, `dsl-init`, to the service: which distributions
//! are up. It is the first thing the guest does, so it also says that the kernel started.

use std::sync::Arc;

use dsl_base_protocol::types::{HostIdle, HostTimeZone};
use dsl_base_protocol::{check, decode, Body, LINK};
use dsx_hal::time_zone;
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_transport::Listener;

use crate::channels::{self, Caller};
use crate::idle;
use crate::power::Power;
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

/// Tells the guest the host's time zone, now and when it changes, until this is dropped.
fn tell_time_zone(shells: &Arc<Shells>) -> time_zone::Follow {
    let shells = Arc::clone(shells);
    time_zone::Follow::new(move |name| {
        let names = time_zone::names(name);
        shells.tell_guest(Body::HostTimeZone(HostTimeZone { names }));
    })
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
    /// once, when the first program is there, or with what is wrong with it.
    pub fn follow(
        mut self,
        session: Arc<Session>,
        shells: Arc<Shells>,
        power: Arc<Power>,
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
            let hello = match hello {
                Some(Body::Hello(hello)) => check(&hello),
                _ => Err("the guest's first program did not say what it is".to_owned()),
            };
            // Before any distribution starts, whose programs may read it once and keep it.
            let _time_zone = hello.is_ok().then(|| tell_time_zone(&shells));
            if hello.is_ok() {
                power.guest_is_there();
            }
            started(hello);
            tell_idle(&shells);
            while let Ok(frame) = guest.recv(None) {
                match decode(&frame) {
                    Ok(Body::DistributionUp(up)) => {
                        session.up(&up.id);
                        power.is_up(&up.id);
                    }
                    Ok(Body::DistributionEnded(ended)) => power.ended(&ended.id, &ended.failure),
                    Ok(Body::ShellNotOpened(shell)) => {
                        shells.opened(shell.shell, Err(shell.failure));
                    }
                    Ok(Body::SettingsRead(read)) => power.settings_read(read),
                    Ok(Body::MemoryUse(used)) => power.memory_use(used),
                    Ok(Body::DisksRemoved(removed)) => power.disks_removed(removed),
                    Ok(
                        Body::Hello(_)
                        | Body::ShellOpened(_)
                        | Body::OpenShell(_)
                        | Body::HostIdle(_)
                        | Body::HostTimeZone(_)
                        | Body::StartDistribution(_)
                        | Body::StopDistribution(_)
                        | Body::AskMemory(_)
                        | Body::RemoveDisks(_)
                        | Body::PowerOff(_),
                    ) => {}
                    Err(why) => eprintln!("dsl-hostd: the guest's first program: {why}"),
                }
            }
            power.guest_is_gone();
            shells.guest_is_gone();
        };
        std::thread::Builder::new()
            .name("dsl-control".into())
            .spawn(run)
            .map(drop)
    }
}
