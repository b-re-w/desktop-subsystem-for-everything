//! Which distributions run: one starts and ends while the others go on.
//!
//! The kernel process has the disks of every installed distribution, and the guest's first program
//! starts one when this service says so ([`Power::start`]). Whoever needs a distribution has it
//! started: a shell, an app of the start menu, and a program of the host that opens its files.
//! Once none runs, the guest powers off, and with it the kernel process and this service.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use dsl_base_protocol::types::{
    AskMemory, DistributionMemory, MemoryUse, OpenShell, PowerOff, SettingsRead, StartDistribution,
    StopDistribution,
};
use dsl_base_protocol::Body;
use dsx_transport::Connection;

use crate::integration::is_sandbox;
use crate::own_settings;
use crate::session::Session;
use crate::shells::Shells;

/// Gives what a distribution sees of the host's folders, as words for the guest.
type SharesOf = dyn Fn(&str) -> Vec<String> + Send + Sync;

/// What the integration has to do with a distribution's start.
pub struct Joined {
    pub shares: Box<SharesOf>,
    /// Its own file was read, which may turn the host's drives off. Called on a thread that may
    /// wait.
    pub settings_read: Arc<dyn Fn(&str) + Send + Sync>,
}

#[derive(Default)]
struct Now {
    /// The guest's first program takes messages.
    there: bool,
    /// The distributions to start once it does.
    wanted: Vec<String>,
    /// The number of the last question about memory, and who waits for each answer.
    last: u64,
    asked: BTreeMap<u64, Sender<Vec<DistributionMemory>>>,
}

pub struct Power {
    state: PathBuf,
    session: Arc<Session>,
    shells: Arc<Shells>,
    joined: OnceLock<Joined>,
    now: Mutex<Now>,
}

impl Power {
    /// `first` start as soon as the guest is there.
    pub fn new(
        state: &Path,
        session: Arc<Session>,
        shells: Arc<Shells>,
        first: &[String],
    ) -> Power {
        Power {
            state: state.to_owned(),
            session,
            shells,
            joined: OnceLock::new(),
            now: Mutex::new(Now {
                wanted: first.to_vec(),
                ..Now::default()
            }),
        }
    }

    /// Joins the integration with every start from here on. Once, before the guest starts.
    pub fn join(&self, joined: Joined) {
        let _ = self.joined.set(joined);
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has the distribution `id` run, and does not wait until it does.
    pub fn start(&self, id: &str) -> Result<(), String> {
        if !self.session.begin(id)? {
            return Ok(());
        }
        {
            let mut now = self.now();
            if !now.there {
                now.wanted.push(id.to_owned());
                return Ok(());
            }
        }
        self.tell_start(id);
        Ok(())
    }

    fn tell_start(&self, id: &str) {
        let shares = self.joined.get().map(|joined| (joined.shares)(id));
        let start = StartDistribution {
            id: id.to_owned(),
            chosen: Some(own_settings::chosen(&self.state, id)),
            sandbox: is_sandbox(),
            shares: shares.unwrap_or_default(),
        };
        self.shells.tell_guest(Body::StartDistribution(start));
    }

    /// Has the distribution `id` run, and waits until it is up.
    pub fn start_and_wait(&self, id: &str) -> Result<(), String> {
        self.start(id)?;
        self.session.wait_until_up(id)
    }

    /// Ends the distribution `id`, and waits until it is off. The others go on.
    pub fn stop(&self, id: &str, force: bool) {
        if self.session.begin_end(id, force) {
            let id = id.to_owned();
            (self.shells).tell_guest(Body::StopDistribution(StopDistribution { id, force }));
        }
        self.session.wait_until_off(id);
    }

    /// Opens the shell that is asked for, in a distribution that starts for it when it is off. No
    /// user is the distribution's default user.
    pub fn shell(&self, mut asked: OpenShell) -> Result<Box<dyn Connection>, String> {
        self.start_and_wait(&asked.distribution)?;
        if asked.user.is_empty() {
            asked.user = self.default_user(&asked.distribution);
            // A user that is gone locks nobody out of the distribution.
            asked.user_or_root = true;
        }
        self.shells.open(asked)
    }

    /// Whose the shells, the apps and the files of the distribution `id` are that the host opens
    /// without naming anybody.
    pub fn default_user(&self, id: &str) -> String {
        own_settings::default_user(&self.state, id)
    }

    /// How much memory the programs of each distribution that runs use, as the guest counts it
    /// now.
    pub fn memory(&self) -> Result<Vec<DistributionMemory>, String> {
        let gone = "DSL is shutting down";
        let answer = {
            let mut now = self.now();
            if !now.there {
                // Nothing of the guest's runs yet.
                return Ok(Vec::new());
            }
            now.last += 1;
            let request = now.last;
            let (answers, answer) = channel();
            now.asked.insert(request, answers);
            (self.shells).tell_guest(Body::AskMemory(AskMemory { request }));
            answer
        };
        answer.recv().map_err(|_| gone.to_owned())
    }

    /// The guest's first program takes messages.
    pub fn guest_is_there(&self) {
        let wanted = {
            let mut now = self.now();
            now.there = true;
            std::mem::take(&mut now.wanted)
        };
        for id in wanted {
            self.tell_start(&id);
        }
    }

    /// It is gone, and answers nothing more.
    pub fn guest_is_gone(&self) {
        let mut now = self.now();
        now.there = false;
        now.asked.clear();
    }

    /// The guest counted the memory.
    pub fn memory_use(&self, used: MemoryUse) {
        if let Some(waits) = self.now().asked.remove(&used.request) {
            let _ = waits.send(used.distributions);
        }
    }

    /// The file systems of a distribution are there, and its own settings were read.
    pub fn settings_read(&self, read: SettingsRead) {
        let SettingsRead { id, first } = read;
        // The guest names it: only what was asked for is a folder of the state.
        if !self.session.is_on(&id) {
            return;
        }
        let first = first.unwrap_or_default();
        if let Err(why) = own_settings::keep_first(&self.state, &id, &first) {
            eprintln!("dsl-hostd: what {id} sets itself is not kept: {why}");
        }
        self.session.there(&id);
        if let Some(joined) = self.joined.get() {
            let settings_read = Arc::clone(&joined.settings_read);
            let run = move || settings_read(&id);
            let done = std::thread::Builder::new()
                .name("dsl-settings".into())
                .spawn(run);
            if let Err(why) = done {
                eprintln!("dsl-hostd: what a distribution sets itself is not heard: {why}");
            }
        }
    }

    /// A distribution ended. With the last one the guest powers off, and nobody has to press its
    /// power button.
    pub fn ended(&self, id: &str, failure: &str) {
        if self.session.ended(id, failure) {
            self.shells.tell_guest(Body::PowerOff(PowerOff {}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::own_settings::Setting;
    use dsl_base_protocol::decode;
    use dsl_base_protocol::types::Settings;
    use dsx_transport::memory::{connection_pair, MemoryConnection};

    /// A service with the distributions `a` and `b`, of which `a` starts first, and its guest.
    fn power(name: &str) -> (Arc<Power>, MemoryConnection, PathBuf) {
        let state = std::env::temp_dir().join(format!("dsl-power-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let first = ["a".to_owned()];
        let session = Arc::new(Session::new(&["a".into(), "b".into()], &first));
        let shells = Arc::new(Shells::new(Arc::clone(&session)));
        let (service, guest) = connection_pair();
        shells.guest_is_there(service.try_clone_sender());
        let power = Arc::new(Power::new(&state, session, shells, &first));
        (power, guest, state)
    }

    fn told(guest: &mut MemoryConnection) -> Body {
        decode(&guest.recv(None).unwrap()).unwrap()
    }

    fn started(guest: &mut MemoryConnection) -> StartDistribution {
        match told(guest) {
            Body::StartDistribution(start) => start,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn l_fr13_only_the_distribution_that_is_asked_for_starts() {
        let (power, mut guest, state) = power("starts");
        own_settings::choose(&state, "b", Setting::HostName, Some("work")).unwrap();
        power.guest_is_there();
        assert_eq!(started(&mut guest).id, "a");
        power.session.up("a");
        // Asked for again it is there already.
        power.start_and_wait("a").unwrap();
        power.start("b").unwrap();
        let start = started(&mut guest);
        assert_eq!(start.id, "b");
        // With what the user chose for that one.
        assert_eq!(start.chosen.unwrap().host_name.as_deref(), Some("work"));
        assert!(power.start("c").is_err());
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr13_the_guest_powers_off_with_its_last_distribution_alone() {
        let (power, mut guest, state) = power("ends");
        power.guest_is_there();
        started(&mut guest);
        power.session.up("a");
        power.start("b").unwrap();
        started(&mut guest);
        power.session.up("b");
        let stopping = {
            let power = Arc::clone(&power);
            std::thread::spawn(move || power.stop("b", false))
        };
        let Body::StopDistribution(stop) = told(&mut guest) else {
            panic!("the guest was told something else");
        };
        assert_eq!((stop.id.as_str(), stop.force), ("b", false));
        power.ended("b", "");
        stopping.join().unwrap();
        assert!(power.session.is_on("a"));
        // One that is off is not asked to end, so the next word is of `a`.
        power.stop("b", true);
        power.ended("a", "");
        assert!(matches!(told(&mut guest), Body::PowerOff(_)));
        assert!(power.start("a").is_err());
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr11_a_shell_is_the_default_users_unless_another_is_named() {
        let (power, mut guest, state) = power("users");
        power.guest_is_there();
        started(&mut guest);
        power.session.up("a");
        let mut asked = |user: &str| {
            let shell = OpenShell {
                distribution: "a".into(),
                user: user.into(),
                ..OpenShell::default()
            };
            let opening = {
                let power = Arc::clone(&power);
                std::thread::spawn(move || drop(power.shell(shell)))
            };
            let Body::OpenShell(told) = told(&mut guest) else {
                panic!("the guest was asked for something else");
            };
            power.shells.opened(told.shell, Err("no".into()));
            opening.join().unwrap();
            (told.user, told.user_or_root)
        };
        assert_eq!(asked(""), ("root".into(), true));
        own_settings::choose(&state, "a", Setting::DefaultUser, Some("ana")).unwrap();
        // At once, while it runs, and for that one alone.
        assert_eq!(asked(""), ("ana".into(), true));
        assert_eq!(asked("root"), ("root".into(), false));
        assert_eq!(own_settings::default_user(&state, "b"), "root");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr19_what_a_distribution_says_of_itself_is_kept_for_that_one_alone() {
        let (power, _guest, state) = power("says");
        let read = |id: &str| {
            power.settings_read(SettingsRead {
                id: id.into(),
                first: Some(Settings {
                    default_user: Some("ana".into()),
                    ..Settings::default()
                }),
            });
        };
        read("a");
        // One that nobody started, or that is no distribution, says nothing.
        read("b");
        read("../x");
        assert_eq!(own_settings::default_user(&state, "a"), "ana");
        assert_eq!(own_settings::default_user(&state, "b"), "root");
        assert_eq!(std::fs::read_dir(&state).unwrap().count(), 1);
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr13_the_memory_is_what_the_guest_counts_when_it_is_asked() {
        let (power, mut guest, state) = power("memory");
        assert_eq!(power.memory(), Ok(Vec::new()));
        power.guest_is_there();
        started(&mut guest);
        let asking = |power: &Arc<Power>| {
            let power = Arc::clone(power);
            std::thread::spawn(move || power.memory())
        };
        let answer = asking(&power);
        let Body::AskMemory(ask) = told(&mut guest) else {
            panic!("the guest was asked for something else");
        };
        let distributions = vec![DistributionMemory {
            id: "a".into(),
            private_kb: 7,
            ..DistributionMemory::default()
        }];
        power.memory_use(MemoryUse {
            request: ask.request,
            distributions: distributions.clone(),
        });
        assert_eq!(answer.join().unwrap(), Ok(distributions));
        let answer = asking(&power);
        told(&mut guest);
        power.guest_is_gone();
        assert!(answer.join().unwrap().is_err());
        std::fs::remove_dir_all(state).unwrap();
    }
}
