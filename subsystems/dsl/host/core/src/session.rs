//! What the service knows of the user's guest, and tells whoever asks.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use dsl_integration_protocol::{Distribution, DistributionState, Distributions};
use dsx_process::session::SessionState;
use dsx_protocol::host_api::types::{self, envelope::Body, Envelope};
use dsx_transport::{FrameSender, TransportError};

/// Each state of the guest and the local API's word for it.
const STATES: [(SessionState, types::SessionState); 7] = [
    (SessionState::Stopped, types::SessionState::Stopped),
    (SessionState::Starting, types::SessionState::Starting),
    (SessionState::Active, types::SessionState::Active),
    (SessionState::Dozing, types::SessionState::Dozing),
    (SessionState::Frozen, types::SessionState::Frozen),
    (SessionState::Stopping, types::SessionState::Stopping),
    (SessionState::Stalled, types::SessionState::Stalled),
];

/// The guest as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: SessionState,
    /// Why it stopped, in words for the user. Empty while it runs.
    pub reason: String,
    /// What is wrong while it runs, such as a distribution that did not start.
    pub problem: String,
}

impl Status {
    /// The status the local API's fields carry; `None` for a state this program does not know.
    pub fn from_wire(state: i32, reason: String, problem: String) -> Option<Status> {
        let (state, _) = STATES.into_iter().find(|(_, wire)| *wire as i32 == state)?;
        Some(Status {
            state,
            reason,
            problem,
        })
    }

    fn state_to_wire(&self) -> i32 {
        STATES
            .iter()
            .find(|(state, _)| *state == self.state)
            .map_or(0, |(_, wire)| *wire as i32)
    }

    pub fn to_wire(&self) -> types::Status {
        types::Status {
            state: self.state_to_wire(),
            last_reason: self.reason.clone(),
            problem: self.problem.clone(),
            ..Default::default()
        }
    }

    fn change(&self) -> Vec<u8> {
        dsx_protocol::host_api::encode(&Envelope {
            body: Some(Body::StatusChange(types::StatusChange {
                state: self.state_to_wire(),
                last_reason: self.reason.clone(),
                problem: self.problem.clone(),
                ..Default::default()
            })),
        })
    }
}

struct Now {
    status: Status,
    /// Every distribution of the guest.
    all: Vec<String>,
    /// The distributions that are not up yet, and those that are.
    awaited: Vec<String>,
    up: Vec<String>,
    /// Why each one that ended by itself did.
    failures: BTreeMap<String, String>,
    watches: Vec<Box<dyn FrameSender>>,
    /// Who hears how each distribution is, by [`Session::watch_distributions`]'s numbers.
    distribution_watches: BTreeMap<u64, Box<dyn FrameSender>>,
    last_watch: u64,
}

/// The guest of this service, from its start until it stopped. The service lives as long.
pub struct Session(Mutex<Now>, Condvar);

impl Session {
    /// A guest that starts, with these distributions.
    pub fn new(distributions: &[String]) -> Session {
        let now = Now {
            status: Status {
                state: SessionState::Starting,
                reason: String::new(),
                problem: String::new(),
            },
            all: distributions.to_vec(),
            awaited: distributions.to_vec(),
            up: Vec::new(),
            failures: BTreeMap::new(),
            watches: Vec::new(),
            distribution_watches: BTreeMap::new(),
            last_watch: 0,
        };
        Session(Mutex::new(now), Condvar::new())
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the status, and tells each watch when that changed anything. A watch whose program
    /// left is forgotten.
    fn change(&self, change: impl FnOnce(&mut Now)) {
        let mut now = self.now();
        let before = (now.status.clone(), now.distributions());
        change(&mut now);
        if now.status != before.0 {
            let frame = now.status.change();
            now.watches.retain_mut(|watch| watch.send(&frame).is_ok());
        }
        let distributions = now.distributions();
        if distributions != before.1 {
            let frame = told(distributions);
            (now.distribution_watches).retain(|_, watch| watch.send(&frame).is_ok());
        }
        drop(now);
        self.1.notify_all();
    }

    pub fn status(&self) -> Status {
        self.now().status.clone()
    }

    /// Tells `watch` the status now and at every change.
    pub fn watch(&self, mut watch: Box<dyn FrameSender>) -> Result<(), TransportError> {
        let mut now = self.now();
        watch.send(&now.status.change())?;
        now.watches.push(watch);
        Ok(())
    }

    /// Tells `watch` how each distribution is, now and at every change, until
    /// [`Session::unwatch_distributions`] is given the number this returns.
    pub fn watch_distributions(
        &self,
        mut watch: Box<dyn FrameSender>,
    ) -> Result<u64, TransportError> {
        let mut now = self.now();
        watch.send(&told(now.distributions()))?;
        now.last_watch += 1;
        let number = now.last_watch;
        now.distribution_watches.insert(number, watch);
        Ok(number)
    }

    pub fn unwatch_distributions(&self, number: u64) {
        self.now().distribution_watches.remove(&number);
    }

    /// The distribution `id` is up; with the last one, so is the guest.
    pub fn up(&self, id: &str) {
        self.change(|now| {
            now.arrived(id);
            now.up.push(id.to_owned());
        });
    }

    /// The distribution `id` ended, with `failure` when it was not asked to.
    pub fn ended(&self, id: &str, failure: &str) {
        self.change(|now| {
            if !failure.is_empty() {
                now.status.problem = format!("{id}: {failure}");
                now.failures.insert(id.to_owned(), failure.to_owned());
            }
            now.arrived(id);
            now.up.retain(|up| up != id);
            // The guest powers off with its last distribution.
            if now.awaited.is_empty() && now.up.is_empty() {
                now.stop();
            }
        });
    }

    /// Sleeps while the distribution `id` starts; an error says why it is not up.
    pub fn wait_until_up(&self, id: &str) -> Result<(), String> {
        let starts = |now: &mut Now| {
            now.status.state == SessionState::Starting && now.awaited.iter().any(|one| one == id)
        };
        let now = (self.1.wait_while(self.now(), starts)).unwrap_or_else(PoisonError::into_inner);
        if now.up.iter().any(|up| up == id) {
            return Ok(());
        }
        Err(match (&now.status.problem, &now.status.reason) {
            (why, _) if !why.is_empty() => why.clone(),
            (_, why) if !why.is_empty() => why.clone(),
            _ => format!("{id} is shut down"),
        })
    }

    /// The guest was asked to shut down.
    pub fn stopping(&self) {
        self.change(Now::stop);
    }

    /// Sleeps until the guest is gone.
    pub fn wait_until_stopped(&self) {
        let runs = |now: &mut Now| now.status.state != SessionState::Stopped;
        drop(self.1.wait_while(self.now(), runs));
    }

    /// The guest is gone.
    pub fn stopped(&self, reason: &str) {
        self.change(|now| {
            now.status = Status {
                state: SessionState::Stopped,
                reason: reason.to_owned(),
                problem: String::new(),
            };
        });
    }
}

/// The frame that says how each distribution is.
fn told(distributions: Vec<Distribution>) -> Vec<u8> {
    dsl_integration_protocol::encode(dsl_integration_protocol::Body::Distributions(
        Distributions { distributions },
    ))
}

impl Now {
    /// How each distribution is.
    fn distributions(&self) -> Vec<Distribution> {
        let state = |id: &String| {
            let (up, awaited) = (self.up.contains(id), self.awaited.contains(id));
            match self.status.state {
                SessionState::Stopped => DistributionState::Stopped,
                SessionState::Stopping if up || awaited => DistributionState::Stopping,
                _ if up => DistributionState::Running,
                _ if awaited => DistributionState::Starting,
                _ => DistributionState::Stopped,
            }
        };
        let one = |id: &String| Distribution {
            id: id.clone(),
            state: state(id) as i32,
            problem: self.failures.get(id).cloned().unwrap_or_default(),
        };
        self.all.iter().map(one).collect()
    }

    fn stop(&mut self) {
        if self.status.state != SessionState::Stopped {
            self.status.state = SessionState::Stopping;
        }
    }

    /// `id` is waited for no more.
    fn arrived(&mut self, id: &str) {
        self.awaited.retain(|awaited| awaited != id);
        if self.awaited.is_empty() && self.status.state == SessionState::Starting {
            self.status.state = SessionState::Active;
        }
    }
}

/// Why the guest ended, in words for the user: `code` is the kernel process's, `how` what the host
/// says of its end ([`crate::running::how_ended`]), `asked` whether it was asked to stop, and `said`
/// the last it said of an error. A kernel that crashed stays down until somebody asks for DSL again.
pub fn why_ended(code: Option<i32>, how: &str, asked: bool, said: &str) -> String {
    match (code, asked) {
        (Some(0), true) => "DSL was stopped".to_owned(),
        (Some(0), false) => "every distribution shut down".to_owned(),
        // The kernel's program did not get as far as the kernel.
        (Some(2), _) => format!("DSL could not start: {said}"),
        _ if said.is_empty() => {
            format!("DSL crashed ({how}); it starts again when it is asked for")
        }
        _ => format!("DSL crashed ({how}; {said}); it starts again when it is asked for"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr1_the_guest_is_up_once_every_distribution_is() {
        let session = Session::new(&["a".into(), "b".into()]);
        session.up("a");
        assert_eq!(session.status().state, SessionState::Starting);
        // One that cannot start keeps the others from nothing, and is told of.
        session.ended("b", "no disk");
        let status = session.status();
        assert_eq!(status.state, SessionState::Active);
        assert_eq!(status.problem, "b: no disk");
        session.stopping();
        session.up("b");
        assert_eq!(session.status().state, SessionState::Stopping);
        session.stopped("DSL was stopped");
        session.stopping();
        assert_eq!(session.status().state, SessionState::Stopped);
        assert_eq!(session.status().reason, "DSL was stopped");
    }

    #[test]
    fn l_fr6_a_shell_waits_for_its_distribution_and_hears_why_it_is_not_up() {
        let session = std::sync::Arc::new(Session::new(&["a".into(), "b".into()]));
        let waiting = {
            let session = std::sync::Arc::clone(&session);
            std::thread::spawn(move || session.wait_until_up("a"))
        };
        session.up("a");
        assert_eq!(waiting.join().unwrap(), Ok(()));
        session.ended("b", "no disk");
        assert_eq!(session.wait_until_up("b"), Err("b: no disk".to_owned()));
        // With its last distribution the guest stops, so DSL is started anew when it is needed.
        session.ended("a", "");
        assert_eq!(session.status().state, SessionState::Stopping);
        assert!(session.wait_until_up("a").is_err());
    }

    #[test]
    fn l_fr1_a_crash_is_told_with_its_reason_and_a_stop_is_no_crash() {
        assert_eq!(
            why_ended(Some(0), "exit status: 0", true, ""),
            "DSL was stopped"
        );
        assert!(
            why_ended(Some(3), "exit status: 3", false, "a fault at 0x10")
                .contains("crashed (exit status: 3; a fault at 0x10)")
        );
        assert!(why_ended(None, "signal: 9 (SIGKILL)", true, "")
            .contains("crashed (signal: 9 (SIGKILL))"));
        let refused = "the kernel could not be run in the container: denied";
        assert_eq!(
            why_ended(Some(2), "exit status: 2", false, refused),
            format!("DSL could not start: {refused}")
        );
    }

    #[test]
    fn x_fr20_each_distribution_is_told_as_it_is() {
        use dsx_transport::Connection;
        let session = Session::new(&["a".into(), "b".into()]);
        let (mut ours, theirs) = dsx_transport::memory::connection_pair();
        let sender = theirs.try_clone_sender().unwrap();
        let number = session.watch_distributions(sender).unwrap();
        let mut heard = || {
            let frame = ours.recv(None).unwrap();
            let Ok(Some(dsl_integration_protocol::Body::Distributions(told))) =
                dsl_integration_protocol::decode(&frame)
            else {
                panic!("something else was told");
            };
            let of = |one: Distribution| (one.id.clone(), one.state(), one.problem);
            told.distributions.into_iter().map(of).collect::<Vec<_>>()
        };
        use DistributionState::{Running, Starting, Stopped, Stopping};
        let two = |a, b, why: &str| [("a".into(), a, String::new()), ("b".into(), b, why.into())];
        assert_eq!(heard(), two(Starting, Starting, ""));
        session.up("a");
        assert_eq!(heard(), two(Running, Starting, ""));
        session.ended("b", "no disk");
        assert_eq!(heard(), two(Running, Stopped, "no disk"));
        session.stopping();
        assert_eq!(heard(), two(Stopping, Stopped, "no disk"));
        // Whoever left is told nothing more, and nothing is kept for it.
        session.unwatch_distributions(number);
        assert!(session.now().distribution_watches.is_empty());
    }

    #[test]
    fn l_fr1_a_status_crosses_to_the_client_as_it_is() {
        let session = Session::new(&["a".into()]);
        session.stopped("why");
        let wire = session.status().to_wire();
        assert_eq!(
            Status::from_wire(wire.state, wire.last_reason, wire.problem),
            Some(session.status())
        );
        assert_eq!(Status::from_wire(0, String::new(), String::new()), None);
    }
}
