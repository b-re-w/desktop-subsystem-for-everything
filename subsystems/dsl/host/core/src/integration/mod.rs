//! DSL's integration with the host: the guest's apps in the host's start menu, their sound, and
//! the files of each side on the other.
//!
//! - [`menu`]: the entries of the guest's apps in the host's start menu, and what they open.
//! - [`opening`]: the connection to the guest that brings the apps and takes what is opened, and
//!   the place where the entries ask for them.
//! - [`opener`]: what an entry runs.
//! - [`shares`]: which of the host's folders and drives each distribution sees.
//! - [`sound`]: which app each sound of the guest is of, for the host's mixer.
//! - `files` (Windows): the distributions' files under `\\dsx`.
//! - [`icons`]: an app's images as the host's icon files.
//! - [`link`]: the places of the host the guest and the entries connect to.
//!
//! What touches one host is under `host/platform/<host>/integration/`.

use std::sync::{Arc, Mutex, PoisonError};

use dsx_base::sandbox::System;
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_transport::{Closer, Connection, Listener, TransportError};

use crate::distros::display_name;
use crate::parts::{Given, Part, Running};

#[cfg(windows)]
#[path = "../../../platform/windows/integration/files.rs"]
pub mod files;
pub mod icons;
pub mod link;
pub mod menu;
pub mod opener;
pub mod opening;
pub mod shares;
pub mod sound;

/// What this build calls itself.
pub const BUILD: &str = concat!("dsl ", env!("CARGO_PKG_VERSION"));

/// Whether DSL is a sandbox on this host, which its apps then say in their names.
pub fn is_sandbox() -> bool {
    System::Linux.is_sandbox_on(System::host())
}

/// Says something for whoever reads the service's log.
fn say(what: &str) {
    eprintln!("dsl-hostd: {what}");
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Serves each connection to `place` on a thread of its own, until the closer is used.
fn listen(
    place: &str,
    carries: Carries,
    name: &'static str,
    serve: impl Fn(Box<dyn Connection>) + Send + Sync + 'static,
) -> Result<Closer, String> {
    link::make_folder(place).map_err(|why| format!("{place}: {why}"))?;
    let mut listener =
        LinkListener::bind(place, carries).map_err(|why| format!("{place}: {why}"))?;
    let closer = listener.closer();
    let serve = Arc::new(serve);
    let run = move || loop {
        match listener.accept(None) {
            Ok(connection) => {
                let serve = Arc::clone(&serve);
                let one = std::thread::Builder::new().name(name.into());
                if let Err(why) = one.spawn(move || serve(connection)) {
                    say(&format!("a connection for {name} is lost: {why}"));
                }
            }
            Err(TransportError::Closed) => return,
            Err(why) => say(&format!("a connection for {name} is lost: {why}")),
        }
    };
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .map_err(|why| why.to_string())?;
    Ok(closer)
}

/// The integration as a part of DSL's service.
#[derive(Default)]
pub struct Integration {
    links: Vec<(String, String)>,
    closers: Vec<Closer>,
    opening: Option<Arc<opening::Opening>>,
    sound: Option<Arc<sound::Sound>>,
    #[cfg(windows)]
    files: Vec<files::Shown>,
}

impl Part for Integration {
    fn name(&self) -> &'static str {
        "integration"
    }

    fn links(&self) -> Vec<(String, String)> {
        self.links.clone()
    }

    fn prepare(&mut self, running: &Running<'_>) -> Result<Given, String> {
        let state = running.state;
        let shares: shares::AllShares = running
            .distributions
            .iter()
            .map(|id| (id.clone(), shares::Shares::read(state, id)))
            .collect();
        let several = running.distributions.len() > 1;
        let names = (running.distributions.iter())
            .map(|id| (id.clone(), several.then(|| display_name(id))))
            .collect();
        let menu = menu::Menu::open(state, names)?;
        let opening = Arc::new(opening::Opening::new(menu, shares.clone()));

        // The entries' place comes first: two services of one state would share its disks, and
        // the second one finds the place taken.
        let place = link::place(state, link::ENTRIES);
        let entries = Arc::clone(&opening);
        self.closers.push(
            listen(&place, Carries::Frames, "entries", move |connection| {
                entries.serve_entry(connection)
            })
            .map_err(|why| format!("DSL runs already, or cannot listen: {why}"))?,
        );
        let place = link::place(state, dsl_integration_protocol::LINK);
        let guest = Arc::clone(&opening);
        self.closers
            .push(listen(&place, Carries::Frames, "apps", move |c| {
                guest.serve_guest(c)
            })?);
        self.links
            .push((dsl_integration_protocol::LINK.to_owned(), place));

        let sound = Arc::new(sound::Sound::default());
        let place = link::place(state, dsl_integration_protocol::SOUND_LINK);
        let guest = Arc::clone(&sound);
        self.closers
            .push(listen(&place, Carries::Frames, "sound", move |c| {
                guest.serve_guest(c)
            })?);
        self.links
            .push((dsl_integration_protocol::SOUND_LINK.to_owned(), place));
        // Only the kernel's process, which plays the sound, connects here.
        let place = link::place(state, "player");
        let player = Arc::clone(&sound);
        self.closers
            .push(listen(&place, Carries::Frames, "player", move |c| {
                player.serve_player(c)
            })?);

        #[cfg(windows)]
        for id in running.distributions {
            let name = format!("{}{id}", dsl_integration_protocol::FILES_LINK);
            let place = link::place(state, &name);
            match files::Shown::start(id, &place, Arc::clone(&opening)) {
                Ok(shown) => {
                    self.files.push(shown);
                    self.links.push((name, place));
                }
                Err(why) => say(&format!("{id}'s files are not shown: {why}")),
            }
        }

        let mut given = shares::given(&shares);
        given.arguments = sound::arguments(state, &place);
        self.opening = Some(opening);
        self.sound = Some(sound);
        Ok(given)
    }

    fn stopped(&mut self) {
        for closer in self.closers.drain(..) {
            closer.close();
        }
        #[cfg(windows)]
        self.files.clear();
        if let Some(opening) = self.opening.take() {
            opening.over();
        }
        if let Some(sound) = self.sound.take() {
            sound.over();
        }
    }
}
