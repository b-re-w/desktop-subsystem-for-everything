//! A distribution's files at `\\dsx\<id>`, through WinFsp. A program of the distribution, run as
//! the distribution's user, serves them, so the guest's kernel says what may be read and changed;
//! it runs only while something of them is open. The place is the installing user's: DSL's
//! service is that user's program, and no other user's files are shown.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsx_files::guest_view::host::{ShownAs, ShownDrive};
use dsx_files::guest_view::{ConnectionStream, Guests};
use dsx_transport::Connection;

use crate::integration::opening::Opening;
use crate::integration::{lock, say};

/// How long a program that opens a file waits for the distribution to start.
const START: Duration = Duration::from_secs(60);

/// The files of every installed distribution.
pub struct Files {
    opening: Arc<Opening>,
    /// Whose they are.
    user: String,
    shown: Mutex<BTreeMap<String, Shown>>,
}

impl Files {
    pub fn new(opening: Arc<Opening>) -> Result<Files, String> {
        Ok(Files {
            opening,
            user: dsx_base::user::current_user_sid().map_err(|why| why.to_string())?,
            shown: Mutex::default(),
        })
    }

    /// Shows the files of these distributions from now on, and of no other.
    pub fn set_installed(&self, distributions: &[String]) {
        let mut shown = lock(&self.shown);
        shown.retain(|id, _| distributions.contains(id));
        for id in distributions {
            if shown.contains_key(id) {
                continue;
            }
            match Shown::start(id, &self.user, Arc::clone(&self.opening)) {
                Ok(one) => {
                    shown.insert(id.clone(), one);
                }
                Err(why) => say(&format!("{id}'s files are not shown: {why}")),
            }
        }
    }

    /// The file server of a distribution. The guest's first program made the connection and says of
    /// which one, before that server has it.
    pub fn serve_guest(&self, connection: Box<dyn Connection>) {
        let mut stream = ConnectionStream::new(connection);
        let guests = dsl_integration_protocol::read_whose_files(&mut stream)
            .ok()
            .and_then(|id| Some(Arc::clone(&lock(&self.shown).get(&id)?.guests)));
        let Some(guests) = guests else {
            return say("a file server is of no distribution");
        };
        if let Err(why) = guests.offer(&self.user, Box::new(stream)) {
            say(&format!("a file server is not understood: error {why}"));
        }
    }
}

/// One distribution's files, shown until this is dropped.
struct Shown {
    guests: Arc<Guests>,
    _drive: ShownDrive,
}

impl Shown {
    fn start(id: &str, user: &str, opening: Arc<Opening>) -> Result<Shown, String> {
        let (own, distribution) = (user.to_owned(), id.to_owned());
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
        // What is open stays with the server it was opened at, which ends with the last of that.
        let (of, seen) = (Arc::downgrade(&guests), user.to_owned());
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
        let drive = ShownDrive::start_as(ShownAs::new(id)?, Arc::clone(&guests), Arc::new(say));
        Ok(Shown {
            guests,
            _drive: drive,
        })
    }
}
