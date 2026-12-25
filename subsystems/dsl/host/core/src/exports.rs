//! Passes the tarball of a distribution from the guest, which writes it over a link of its own, to the
//! `dsl export` that waits for it. Nothing of it is kept here.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dsl_base_protocol::files::{EXPORT_BYTES, EXPORT_DONE, EXPORT_FAILED, EXPORT_LINK};
use dsx_process::link_listener::Carries;
use dsx_transport::{Closer, Connection, Listener, TransportError};

use crate::channels::{self, Caller};

/// Who waits for the tarball of each distribution that is exported.
#[derive(Default)]
pub struct Exports(Mutex<BTreeMap<String, Box<dyn Connection>>>);

impl Exports {
    fn waiting(&self) -> MutexGuard<'_, BTreeMap<String, Box<dyn Connection>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `to` gets the tarball of the distribution `id`, which the guest is asked for after this.
    pub fn wait(&self, id: &str, to: Box<dyn Connection>) {
        self.waiting().insert(id.to_owned(), to);
    }

    /// The guest is done with `id`. Whoever still waits for its tarball hears why none comes.
    pub fn ended(&self, id: &str, why: &str) {
        let Some(mut to) = self.waiting().remove(id) else {
            return;
        };
        let why = match why {
            "" => "the guest ended before it wrote anything",
            why => why,
        };
        let _ = to.send(&[&[EXPORT_FAILED][..], why.as_bytes()].concat());
    }

    /// The guest is gone, and writes none.
    pub fn over(&self) {
        self.waiting().clear();
    }

    /// Takes the guest's connections until the closer is used. Gives the link for the kernel's program.
    pub fn serve(self: &Arc<Self>, state: &Path) -> Result<((String, String), Closer), String> {
        let place = channels::link(state, EXPORT_LINK);
        let mut listener = channels::bind(&place, Carries::Frames, Caller::Guest)?;
        let closer = listener.closer();
        let exports = Arc::clone(self);
        let run = move || loop {
            match listener.accept(None) {
                Ok(guest) => {
                    let exports = Arc::clone(&exports);
                    let one = std::thread::Builder::new().name("dsl-export".into());
                    if let Err(why) = one.spawn(move || exports.pass(guest)) {
                        eprintln!("dsl-hostd: a tarball is lost: {why}");
                    }
                }
                Err(TransportError::Closed) => return,
                Err(why) => eprintln!("dsl-hostd: a tarball is lost: {why}"),
            }
        };
        std::thread::Builder::new()
            .name("dsl-exports".into())
            .spawn(run)
            .map_err(|why| why.to_string())?;
        Ok(((EXPORT_LINK.to_owned(), place), closer))
    }

    /// Passes one tarball on. When whoever waits for it leaves, the guest hears so by the end of its
    /// connection, and writes no more. Its own end follows when it sees this one's.
    fn pass(&self, mut guest: Box<dyn Connection>) {
        let id = guest.recv(None).ok();
        let id = id.and_then(|id| String::from_utf8(id).ok());
        let Some(mut to) = id.and_then(|id| self.waiting().remove(&id)) else {
            return eprintln!("dsl-hostd: the guest wrote a tarball that nobody asked for");
        };
        while let Ok(frame) = guest.recv(None) {
            let is_last = matches!(frame.first(), Some(&(EXPORT_DONE | EXPORT_FAILED)));
            let is_one = is_last || frame.first() == Some(&EXPORT_BYTES);
            if !is_one || to.send(&frame).is_err() || is_last {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_transport::memory::connection_pair;

    #[test]
    fn l_fr14_each_tarball_goes_to_whoever_asked_for_it() {
        let exports = Arc::new(Exports::default());
        let mut asked = ["a", "b"].map(|id| {
            let (command, service) = connection_pair();
            exports.wait(id, Box::new(service));
            command
        });
        // `b` begins first.
        for (at, id) in [(1, "b"), (0, "a")] {
            let (mut guest, theirs) = connection_pair();
            let passing = {
                let exports = Arc::clone(&exports);
                std::thread::spawn(move || exports.pass(Box::new(theirs)))
            };
            guest.send(id.as_bytes()).unwrap();
            guest
                .send(&[&[EXPORT_BYTES], id.as_bytes()].concat())
                .unwrap();
            guest.send(&[EXPORT_DONE]).unwrap();
            // The service closes the connection once it passed all of it on.
            assert!(guest.recv(None).is_err());
            passing.join().unwrap();
            let command = &mut asked[at];
            assert_eq!(command.recv(None).unwrap()[1..], *id.as_bytes());
            assert_eq!(command.recv(None).unwrap(), [EXPORT_DONE]);
            assert!(command.recv(None).is_err());
        }
    }

    #[test]
    fn l_fr14_an_export_that_nobody_or_only_one_side_goes_on_with_ends() {
        let exports = Exports::default();
        let (mut command, service) = connection_pair();
        exports.wait("a", Box::new(service));
        exports.ended("a", "no disk");
        let last = command.recv(None).unwrap();
        assert_eq!((last[0], &last[1..]), (EXPORT_FAILED, &b"no disk"[..]));

        // The command left: the guest is not listened to any longer.
        let (command, service) = connection_pair();
        exports.wait("a", Box::new(service));
        drop(command);
        let (mut guest, theirs) = connection_pair();
        guest.send(b"a").unwrap();
        guest.send(&[EXPORT_BYTES, 1]).unwrap();
        exports.pass(Box::new(theirs));
        assert!(guest.recv(None).is_err());
    }
}
