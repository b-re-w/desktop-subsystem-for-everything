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
//!
//! What touches one host is under `host/platform/<host>/integration/`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use dsx_base::sandbox::System;
use dsx_files::folder::Offered;
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_transport::{Closer, Connection, Listener, TransportError};

use crate::channels::{self, Caller};
use crate::distros::display_name;
use crate::parts::{Given, Part, Running};
use crate::power::Joined;

#[cfg(windows)]
#[path = "../../../platform/windows/integration/files.rs"]
pub mod files;
pub mod icons;
pub mod menu;
pub mod opener;
pub mod opening;
pub mod shares;
pub mod shell_folder;
pub mod sound;

/// The name of the place where an entry asks for its app.
pub const ENTRIES: &str = "entries";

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
    caller: Caller,
    name: &'static str,
    serve: impl Fn(Box<dyn Connection>) + Send + Sync + 'static,
) -> Result<Closer, String> {
    let accept = |listener: &mut LinkListener| listener.accept(None);
    serve_each(channels::bind(place, carries, caller)?, name, accept, serve)
}

/// Serves each connection that `accept` takes from `listener`, as [`listen`] does.
fn serve_each<C: Send + 'static>(
    mut listener: LinkListener,
    name: &'static str,
    accept: impl Fn(&mut LinkListener) -> Result<C, TransportError> + Send + 'static,
    serve: impl Fn(C) + Send + Sync + 'static,
) -> Result<Closer, String> {
    let closer = listener.closer();
    let serve = Arc::new(serve);
    let run = move || loop {
        match accept(&mut listener) {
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

/// The name of each distribution in the entries of its apps, which have it when there are several.
fn names_of(distributions: &[String]) -> BTreeMap<String, Option<String>> {
    let several = distributions.len() > 1;
    let name = |id: &String| (id.clone(), several.then(|| display_name(id)));
    distributions.iter().map(name).collect()
}

/// The integration as a part of DSL's service.
#[derive(Default)]
pub struct Integration {
    links: Vec<(String, String)>,
    closers: Vec<Closer>,
    opening: Option<Arc<opening::Opening>>,
    sound: Option<Arc<sound::Sound>>,
    offered: Option<Arc<Offered>>,
    #[cfg(windows)]
    files: Option<Arc<files::Files>>,
}

impl Part for Integration {
    fn name(&self) -> &'static str {
        "integration"
    }

    fn links(&self) -> Vec<(String, String)> {
        self.links.clone()
    }

    fn offered(&self) -> Option<Arc<Offered>> {
        self.offered.clone()
    }

    fn prepare(&mut self, running: &Running<'_>) -> Result<Given, String> {
        let state = running.state;
        let shares = Arc::new(shares::Sharing::new(state, running.distributions));
        let menu = menu::Menu::open(state, names_of(running.distributions))?;
        let opening = Arc::new(opening::Opening::new(
            menu,
            Arc::clone(&shares),
            Arc::clone(&running.session),
            Arc::clone(&running.power),
        ));
        #[cfg(windows)]
        let files = Arc::new(files::Files::new(Arc::clone(&opening))?);
        let (seen, told) = (Arc::clone(&shares), Arc::downgrade(&opening));
        let (folders, names) = (Arc::clone(&shares), Arc::downgrade(&opening));
        let ports = Arc::clone(&running.ports);
        #[cfg(windows)]
        let shown = Arc::downgrade(&files);
        running.power.join(Joined {
            shares: Box::new(move |id| seen.words(id)),
            settings_read: Arc::new(move |id| {
                if let Some(opening) = told.upgrade() {
                    opening.settings_read(id);
                }
            }),
            installed: Box::new(move |all| {
                folders.set_installed(all);
                ports.set_installed(all);
                if let Some(opening) = names.upgrade() {
                    opening.set_installed(names_of(all));
                }
                #[cfg(windows)]
                if let Some(files) = shown.upgrade() {
                    files.set_installed(all);
                }
            }),
        });

        let place = channels::place(state, ENTRIES);
        let entries = Arc::clone(&opening);
        self.closers.push(listen(
            &place,
            Carries::Frames,
            Caller::User,
            "entries",
            move |connection| entries.serve_entry(connection),
        )?);
        let place = channels::link(state, dsl_integration_protocol::LINK);
        let guest = Arc::clone(&opening);
        self.closers.push(listen(
            &place,
            Carries::Frames,
            Caller::Guest,
            "apps",
            move |c| guest.serve_guest(c),
        )?);
        self.links
            .push((dsl_integration_protocol::LINK.to_owned(), place));

        let sound = Arc::new(sound::Sound::default());
        let place = channels::link(state, dsl_integration_protocol::SOUND_LINK);
        let guest = Arc::clone(&sound);
        self.closers.push(listen(
            &place,
            Carries::Frames,
            Caller::Guest,
            "sound",
            move |c| guest.serve_guest(c),
        )?);
        self.links
            .push((dsl_integration_protocol::SOUND_LINK.to_owned(), place));
        // Only the kernel's process, which plays the sound, connects here.
        let place = channels::link(state, "player");
        let player = Arc::clone(&sound);
        let kept = state.to_owned();
        self.closers.push(listen(
            &place,
            Carries::Frames,
            Caller::Guest,
            "player",
            move |c| player.serve_player(c, &kept),
        )?);

        #[cfg(windows)]
        {
            let place = channels::link(state, dsl_integration_protocol::FILES_LINK);
            files.set_installed(running.distributions);
            let servers = Arc::clone(&files);
            self.closers.push(listen(
                &place,
                Carries::Bytes,
                Caller::Guest,
                "files",
                move |c| servers.serve_guest(c),
            )?);
            self.links
                .push((dsl_integration_protocol::FILES_LINK.to_owned(), place));
            self.files = Some(files);
        }

        // The kernel's process has the shared folders' files opened here.
        let folders = channels::link(state, "folders");
        let offered = shares.offered();
        self.closers.push(serve_each(
            channels::bind(&folders, Carries::Bytes, Caller::Guest)?,
            "folders",
            LinkListener::accept_passing,
            move |connection| {
                if let Err(why) = offered.serve(connection) {
                    say(&format!("a connection for folders ended: {why}"));
                }
            },
        )?);

        let mut given = Given {
            arguments: sound::arguments(state, &place),
            ..Given::default()
        };
        given.arguments.extend(["--offered".to_owned(), folders]);
        self.opening = Some(opening);
        self.sound = Some(sound);
        self.offered = Some(shares.offered());
        Ok(given)
    }

    fn stopped(&mut self) {
        for closer in self.closers.drain(..) {
            closer.close();
        }
        if let Some(offered) = self.offered.take() {
            offered.end();
        }
        #[cfg(windows)]
        drop(self.files.take());
        if let Some(opening) = self.opening.take() {
            opening.over();
        }
        if let Some(sound) = self.sound.take() {
            sound.over();
        }
    }
}
