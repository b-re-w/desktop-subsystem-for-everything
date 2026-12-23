//! A distribution's files at `\\dsx\<id>`, through WinFsp. A program of the distribution, run as
//! the distribution's user, serves them, so the guest's kernel says what may be read and changed;
//! it runs only while something of them is open. The place is the installing user's: DSL's
//! service is that user's program, and no other user's files are shown.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use dsl_integration_protocol::{Body, ServeFiles};
use dsx_files::guest_view::host::{ShownAs, ShownDrive};
use dsx_files::guest_view::Guests;
use dsx_process::link_listener::{Carries, LinkListener};

use crate::integration::opening::Opening;
use crate::integration::say;

/// How long a program that opens a file waits for the distribution to start.
const START: Duration = Duration::from_secs(60);

/// One distribution's files, shown until this is dropped.
pub struct Shown {
    _drive: ShownDrive,
}

impl Shown {
    /// `place` is where the distribution's file server connects.
    pub fn start(id: &str, place: &str, opening: Arc<Opening>) -> Result<Shown, String> {
        let user = dsx_base::user::current_user_sid().map_err(|why| why.to_string())?;
        let listener = LinkListener::bind(place, Carries::Bytes)
            .map_err(|why: io::Error| format!("{place}: {why}"))?;
        let (own, distribution) = (user.clone(), id.to_owned());
        let guests = Guests::on_demand(
            Box::new(move |asked| {
                if asked != own {
                    return false;
                }
                let distribution = distribution.clone();
                let asked =
                    opening.ask(move |_| (Body::ServeFiles(ServeFiles { distribution }), None));
                if let Err(why) = &asked {
                    say(&format!("the guest's files are not there: {why}"));
                }
                asked.is_ok()
            }),
            START,
        );
        guests
            .take_from(&user, Box::new(listener))
            .map_err(|why| why.to_string())?;
        let drive = ShownDrive::start_as(ShownAs::new(id)?, guests, Arc::new(say));
        Ok(Shown { _drive: drive })
    }
}
