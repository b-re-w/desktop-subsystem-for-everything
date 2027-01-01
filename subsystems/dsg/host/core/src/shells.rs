//! The shells that are open. `dsg` asks the service for one, and the service asks the guest's first
//! process, which answers with a connection for that shell alone.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use dsg_guest_protocol::types::{OpenShell, PowerOff};
use dsg_guest_protocol::{encode, Body};
use dsx_transport::{Connection, FrameSender};

/// A shell's connection, or why there is none.
pub type Opened = Result<Box<dyn Connection>, String>;

#[derive(Default)]
struct Now {
    /// The guest's first process, once it said that it is there.
    guest: Option<Box<dyn FrameSender>>,
    /// The number of the last shell.
    last: u64,
    /// What each shell is to be that the guest was not asked for yet, and who waits for it.
    wanted: BTreeMap<u64, (OpenShell, Sender<Opened>)>,
    /// The shells that the guest was asked for.
    asked: BTreeMap<u64, Sender<Opened>>,
    /// How many shells are open or wanted.
    open: usize,
    /// Why there are no more, once the guest ends.
    over: Option<String>,
}

/// The shells of this service's guest.
#[derive(Default)]
pub struct Shells(Mutex<Now>);

/// One that is open, or that somebody waits for. The guest is to end with the last.
pub struct Held<'a>(&'a Shells);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut now = self.0.now();
        now.open -= 1;
        if now.open == 0 {
            now.end("DSG was shutting down");
        }
    }
}

impl Now {
    fn ask(&mut self, mut shell: OpenShell, number: u64, waits: Sender<Opened>) {
        shell.shell = number;
        let sent = (self.guest.as_mut())
            .is_some_and(|guest| guest.send(&encode(Body::OpenShell(shell))).is_ok());
        // One that is not asked for hears so as `waits` is let go of.
        if sent {
            self.asked.insert(number, waits);
        }
    }

    fn end(&mut self, why: &str) {
        self.over.get_or_insert_with(|| why.to_owned());
        if let Some(guest) = &mut self.guest {
            // One that is gone ended already.
            let _ = guest.send(&encode(Body::PowerOff(PowerOff {})));
        }
        self.wanted.clear();
        self.asked.clear();
    }
}

impl Shells {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a shell that somebody is to have. `None` once the guest ends: they have to start another.
    pub fn hold(&self) -> Option<Held<'_>> {
        let mut now = self.now();
        if now.over.is_some() {
            return None;
        }
        now.open += 1;
        Some(Held(self))
    }

    /// Opens a shell, as soon as the guest is there, and gives the connection that carries it.
    pub fn open(&self, shell: OpenShell) -> Opened {
        let (answers, answer) = channel();
        {
            let mut now = self.now();
            now.last += 1;
            let number = now.last;
            if now.guest.is_some() {
                now.ask(shell, number, answers);
            } else {
                now.wanted.insert(number, (shell, answers));
            }
        }
        answer.recv().unwrap_or_else(|_| {
            let over = self.now().over.clone();
            Err(over.unwrap_or_else(|| "the guest does not answer".to_owned()))
        })
    }

    /// The guest's first process is there, and is asked for what was wanted until now.
    pub fn guest_is_there(&self, guest: Box<dyn FrameSender>) {
        let mut now = self.now();
        now.guest = Some(guest);
        if now.over.is_some() {
            now.end("");
            return;
        }
        for (number, (shell, waits)) in std::mem::take(&mut now.wanted) {
            now.ask(shell, number, waits);
        }
    }

    /// The guest answered for the shell `number`. One that nobody waits for is closed.
    pub fn opened(&self, number: u64, how: Opened) {
        let waits = self.now().asked.remove(&number);
        if let Some(waits) = waits {
            let _ = waits.send(how);
        }
    }

    /// Ends the guest, and says to everybody who waits why.
    pub fn end(&self, why: &str) {
        self.now().end(why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsg_guest_protocol::decode;
    use dsx_transport::memory::connection_pair;
    use std::sync::Arc;

    fn open(shells: &Arc<Shells>) -> std::thread::JoinHandle<Result<(), String>> {
        let shells = Arc::clone(shells);
        std::thread::spawn(move || {
            let held = shells.hold().ok_or("over")?;
            let opened = shells.open(OpenShell::default()).map(drop);
            drop(held);
            opened
        })
    }

    #[test]
    fn g_fr1_a_shell_waits_for_the_guest_and_the_last_one_ends_it() {
        let shells = Arc::new(Shells::default());
        let waiting = open(&shells);
        while shells.now().wanted.is_empty() {
            std::thread::yield_now();
        }
        let (service, mut guest) = connection_pair();
        shells.guest_is_there(service.try_clone_sender().unwrap());
        let Ok(Body::OpenShell(asked)) = decode(&guest.recv(None).unwrap()) else {
            panic!("the guest was asked for something else");
        };
        // One that nobody asked for is let go.
        shells.opened(asked.shell + 1, Ok(Box::new(connection_pair().0)));
        shells.opened(asked.shell, Ok(Box::new(connection_pair().0)));
        assert_eq!(waiting.join().unwrap(), Ok(()));
        let last = decode(&guest.recv(None).unwrap()).unwrap();
        assert_eq!(last, Body::PowerOff(PowerOff {}));
        assert!(shells.hold().is_none());
    }

    #[test]
    fn g_fr1_whoever_waits_hears_why_the_guest_ended() {
        let shells = Arc::new(Shells::default());
        let waiting = open(&shells);
        while shells.now().wanted.is_empty() {
            std::thread::yield_now();
        }
        shells.end("the kernel stopped");
        assert_eq!(
            waiting.join().unwrap(),
            Err("the kernel stopped".to_owned())
        );
    }
}
