//! Hears from a distribution whose system comes in pieces what its user installed (`Installed`), so that the
//! features it is for are kept, and what a start of it may run (`Starts`), so that it starts without a connection.

use std::path::Path;
use std::sync::Arc;

use dsl_integration_protocol::{answer, decode, send, Body, Opened, FEATURES_LINK};
use dsx_process::link_listener::Carries;
use dsx_transport::{Closer, Connection};

use crate::channels::{self, Caller};
use crate::integration::{listen, BUILD};
use crate::power::Power;

/// Serves the distributions until the closer is used. Gives the link for the kernel's program.
pub fn serve(state: &Path, power: &Arc<Power>) -> Result<((String, String), Closer), String> {
    let place = channels::link(state, FEATURES_LINK);
    let power = Arc::downgrade(power);
    let hear = move |mut guest: Box<dyn Connection>| {
        let Some(power) = power.upgrade() else {
            return;
        };
        if let Err(why) = heard(&mut *guest, &power) {
            eprintln!("dsl-hostd: what was installed is not heard: {why}");
        }
    };
    let closer = listen(&place, Carries::Frames, Caller::Guest, "features", hear)?;
    Ok(((FEATURES_LINK.to_owned(), place), closer))
}

fn heard(guest: &mut dyn Connection, power: &Power) -> Result<(), String> {
    answer(guest, BUILD).map_err(|why| why.to_string())?;
    // It says what it has to, and leaves.
    while let Ok(frame) = guest.recv(None) {
        let done = match decode(&frame)? {
            Some(Body::Installed(installed)) => power.user_installed(&installed),
            Some(Body::Starts(starts)) => power.may_start(&starts),
            _ => return Err("it says something else".into()),
        };
        let error = done.err().unwrap_or_default();
        send(guest, Body::Opened(Opened { request: 0, error }))?;
    }
    Ok(())
}
