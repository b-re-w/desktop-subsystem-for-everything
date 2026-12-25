//! A distribution's files at `\\dsx\<id>`, through WinFsp. A program of the distribution, run as
//! the distribution's user, serves them, so the guest's kernel says what may be read and changed;
//! it runs only while something of them is open. The place is the installing user's: DSL's
//! service is that user's program, and no other user's files are shown.

use std::sync::Arc;
use std::time::Duration;

use dsx_files::guest_view::host::{ShownAs, ShownDrive};
use dsx_files::guest_view::Guests;
use dsx_process::link_listener::Carries;

use crate::channels::{self, Caller};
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
        let listener = channels::bind(place, Carries::Bytes, Caller::Guest)?;
        let (own, distribution) = (user.clone(), id.to_owned());
        let asks = Arc::clone(&opening);
        let guests = Guests::on_demand(
            Box::new(move |asked| {
                if asked != own {
                    return false;
                }
                let asked = asks.serve_files(distribution.clone());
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
        // What is open stays with the server it was opened at, which ends with the last of that.
        let (of, seen) = (Arc::downgrade(&guests), user);
        opening.on_new_user(
            id,
            Box::new(move || {
                let guests = of.upgrade();
                if let Some((guests, server)) =
                    guests.and_then(|all| Some((all.clone(), all.latest()?)))
                {
                    guests.gone(&seen, &server);
                }
            }),
        );
        let drive = ShownDrive::start_as(ShownAs::new(id)?, guests, Arc::new(say));
        Ok(Shown { _drive: drive })
    }
}
