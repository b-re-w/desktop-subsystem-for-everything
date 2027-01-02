//! The default user of a distribution that DSL installed, who is set up as it is opened for the
//! first time. As with WSL, that is the first shell somebody opens in a terminal without a command:
//! it asks for a name and a password, and opens once the user is there. Until then what nobody can
//! be asked for (a command, an app, the distribution's files) is root's, and whoever comes while
//! the user is being asked waits. A distribution that has an ordinary user already takes that one,
//! and one that was imported is not asked for: its own file names the user, or it is root.
//!
//! One whose publisher says how its first user is made ([`crate::publisher`]) has that done instead, by root
//! in the same terminal, and the user is the one with the number that the publisher says. When that fails no
//! shell opens, and the next opening does it again.
//!
//! The password is typed in the distribution's own `passwd`. Nothing of it is kept here.

use std::io;
use std::path::Path;

use dsx_files::file_write::replace_on_disk;
use dsx_process::new_user::{self, is_new_name, Asks as AsksUser, NO_NAME};
pub use dsx_process::new_user::{offered_name, GIVEN_UP, NAME_NOT_TAKEN};

use crate::distros::display_name;
use crate::integration::opener;
use crate::own_settings::{self, Setting, Settings};
use crate::{commands, layout, publisher};
use dsx_files::lock::Lock;

/// Whether the distribution `id` has no default user yet: nobody was chosen here, its own file
/// named nobody as it last started, and it was not imported.
pub fn is_needed(state: &Path, id: &str) -> bool {
    own_settings::chosen(state, id).default_user.is_none()
        && own_settings::first(state, id).default_user.is_none()
        && !layout::imported(state, id).exists()
}

/// Has the distribution whose folder is `folder`, which is imported with the users it has, never ask for
/// one. The mark is there before the distribution is installed, so nobody finds it without.
pub fn is_imported(folder: &Path) -> io::Result<()> {
    replace_on_disk(&folder.join(layout::IMPORTED), b"", "new")
}

/// The settings of the distribution `id` as they are shown: without a default user while nobody
/// was set up.
pub fn shown_settings(state: &Path, id: &str) -> Settings {
    let mut now = own_settings::now(state, id);
    if is_needed(state, id) {
        now.default_user = None;
    }
    now
}

/// Makes `user` the default user of the distribution `id`. The first one has the shared folders and
/// the list of apps at once when it runs; for a later one these change with its next start.
pub fn choose(state: &Path, id: &str, user: &str) -> Result<(), String> {
    let is_first = is_needed(state, id);
    own_settings::choose(state, id, Setting::DefaultUser, Some(user))?;
    if is_first {
        if let Err(why) = opener::use_default_user(state, id) {
            eprintln!(
                "dsl: what {id} sees of this computer is {user}'s from its next start on: {why}"
            );
        }
    }
    Ok(())
}

/// Sleeps while somebody sets up the default user of the distribution `id` in another window.
pub fn wait(state: &Path, id: &str) -> Result<(), String> {
    if is_needed(state, id) {
        hold(state, id)?;
    }
    Ok(())
}

/// The right to set the user up, which one program at a time has.
fn hold(state: &Path, id: &str) -> Result<Lock, String> {
    new_user::hold(&layout::asking(state, id), "dsl", id)
}

/// Sets up the default user of the distribution `id` in this terminal, unless there is one. An
/// error when the user gave up: the next opening asks again.
pub fn set_up(state: &Path, id: &str) -> Result<(), String> {
    if !is_needed(state, id) {
        return Ok(());
    }
    // Its own file is read as it starts.
    opener::start(state, id)?;
    settle(state, id, &mut Here { state, id })
}

/// Sets up the default user of the distribution `id` with a name and a password that were asked for
/// elsewhere, as the settings app does. As at the first opening, nothing is done when there is one already, and
/// a person that the distribution has is taken.
pub fn set_up_with(state: &Path, id: &str, user: &str, password: &str) -> Result<(), String> {
    if !is_new_name(user) {
        return Err(NO_NAME.to_owned());
    }
    if !is_needed(state, id) {
        return Ok(());
    }
    opener::start(state, id)?;
    let mut given = Given {
        here: Here { state, id },
        user,
        password,
        asked: false,
    };
    settle(state, id, &mut given)
}

/// The answers that were given before.
struct Given<'a> {
    here: Here<'a>,
    user: &'a str,
    password: &'a str,
    asked: bool,
}

impl Asks for Given<'_> {
    fn users(&mut self) -> Result<String, String> {
        self.here.users()
    }

    fn by_publisher(&mut self) -> Result<Option<i32>, String> {
        Ok(None)
    }
}

impl AsksUser for Given<'_> {
    fn make(&mut self, user: &str) -> Result<i32, String> {
        let code = commands::add_user_with(self.here.state, self.here.id, user, self.password)?;
        match code {
            NAME_NOT_TAKEN => Err(format!("{} does not take the name {user}", self.here.id)),
            GIVEN_UP => Err(format!("{} did not take the password", self.here.id)),
            code => Ok(code),
        }
    }

    fn host_user(&self) -> String {
        String::new()
    }

    fn say(&mut self, _: &str) {}

    fn ask(&mut self, _: &str) -> Result<Option<String>, String> {
        // It is answered once: nobody is there to be asked for another.
        let first = !std::mem::replace(&mut self.asked, true);
        Ok(first.then(|| self.user.to_owned()))
    }
}

/// What setting up a user asks of the distribution, and of the user.
trait Asks: AsksUser {
    /// The distribution's `/etc/passwd`.
    fn users(&mut self) -> Result<String, String>;
    /// Has the publisher's command make the first user in this terminal, and gives the code it ended with.
    /// `None` when there is no terminal for it, as whoever asks has the answers already.
    fn by_publisher(&mut self) -> Result<Option<i32>, String>;
}

fn settle(state: &Path, id: &str, asks: &mut impl Asks) -> Result<(), String> {
    let _held = hold(state, id)?;
    // Another window may have set one up meanwhile.
    if !is_needed(state, id) {
        return Ok(());
    }
    let publisher = publisher::read(state, id);
    let done = match &publisher.first_user {
        Some(_) => asks.by_publisher()?,
        None => None,
    };
    let user = match (done, publisher.uid) {
        (Some(0), uid) => by_number(&asks.users()?, uid).ok_or_else(|| nobody(id))?,
        (Some(_), _) => return Err(nobody(id)),
        (None, _) => match first_person(&asks.users()?) {
            Some(user) => user,
            None => new_user::make(&display_name(id), asks)?.ok_or_else(|| nobody(id))?,
        },
    };
    choose(state, id, &user)
}

fn nobody(id: &str) -> String {
    let name = display_name(id);
    format!("{name} has no default user yet, so no shell opens; the next one asks again")
}

/// Has root of the distribution `id` run what its publisher makes the first user with, in this terminal, and
/// gives the code it ends with.
pub fn run_publishers(state: &Path, id: &str) -> Result<i32, String> {
    match publisher::read(state, id).first_user {
        Some(command) => commands::run_as_root(state, id, command),
        None => Err(format!(
            "the publisher of {id} says nothing of its first user"
        )),
    }
}

/// The first user of `/etc/passwd` who is a person and may open a shell.
fn first_person(passwd: &str) -> Option<String> {
    let people = who_open(passwd).filter(|(uid, _)| (1000..60000).contains(uid));
    people.min().map(|(_, name)| name)
}

/// The user with this number, or without one the first person, or root when there is none.
fn by_number(passwd: &str, uid: Option<u32>) -> Option<String> {
    match uid {
        Some(uid) => (who_open(passwd).find(|(own, _)| *own == uid)).map(|(_, name)| name),
        None => first_person(passwd).or_else(|| by_number(passwd, Some(0))),
    }
}

/// The number and the name of each user who may open a shell.
fn who_open(passwd: &str) -> impl Iterator<Item = (u32, String)> + '_ {
    passwd.lines().filter_map(|line| {
        let parts: Vec<&str> = line.split(':').collect();
        let [name, _, uid, _, _, _, shell] = parts[..] else {
            return None;
        };
        let program = shell.rsplit('/').next();
        let opens = !matches!(program, Some("nologin" | "false" | "sync"));
        let name = dsl_base_protocol::settings::user_name(name).ok()?;
        opens.then_some((uid.parse().ok()?, name))
    })
}

/// This terminal, and the distribution that runs.
struct Here<'a> {
    state: &'a Path,
    id: &'a str,
}

impl Here<'_> {
    /// Does what these words of `dsl` say in a program of its own, which reads the terminal alone and leaves
    /// it with its end: the shell that opens afterwards has every key.
    fn apart(&self, words: &[&str]) -> Result<i32, String> {
        let own = std::env::current_exe().map_err(|why| why.to_string())?;
        let done = std::process::Command::new(&own)
            .arg("--state")
            .arg(self.state)
            .args(words)
            .status()
            .map_err(|why| format!("{}: {why}", own.display()))?;
        Ok(done.code().unwrap_or(GIVEN_UP))
    }
}

impl Asks for Here<'_> {
    fn users(&mut self) -> Result<String, String> {
        commands::said_to_root(self.state, self.id, "cat /etc/passwd")
    }

    fn by_publisher(&mut self) -> Result<Option<i32>, String> {
        self.apart(&["first-user", self.id]).map(Some)
    }
}

impl AsksUser for Here<'_> {
    fn make(&mut self, user: &str) -> Result<i32, String> {
        self.apart(&["add-user", self.id, user])
    }

    fn host_user(&self) -> String {
        new_user::host_name()
    }

    fn say(&mut self, line: &str) {
        println!("{line}");
    }

    fn ask(&mut self, question: &str) -> Result<Option<String>, String> {
        new_user::ask_here(question)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::path::PathBuf;

    const SYSTEM: &str = "root:x:0:0:root:/root:/bin/bash\n\
                          nobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n\
                          builds:x:1000:1000::/:/usr/sbin/nologin\n";

    /// A state with the distributions `a` and `b`.
    fn two(name: &str) -> PathBuf {
        let state = std::env::temp_dir().join(format!("dsl-first-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        for id in ["a", "b"] {
            std::fs::create_dir_all(layout::distribution(&state, id)).unwrap();
        }
        std::fs::write(layout::installed(&state), "a\nb\n").unwrap();
        state
    }

    /// A user who types these lines, in a distribution whose `add-user` ends with these codes.
    struct Fake {
        users: String,
        types: VecDeque<&'static str>,
        codes: VecDeque<i32>,
        /// What the publisher's command ends with, and whom it makes.
        published: Option<(i32, &'static str)>,
        made: Vec<String>,
        questions: usize,
    }

    fn fake(types: &[&'static str], codes: &[i32]) -> Fake {
        Fake {
            users: SYSTEM.to_owned(),
            types: types.iter().copied().collect(),
            codes: codes.iter().copied().collect(),
            published: None,
            made: Vec::new(),
            questions: 0,
        }
    }

    impl Asks for Fake {
        fn users(&mut self) -> Result<String, String> {
            Ok(self.users.clone())
        }
        fn by_publisher(&mut self) -> Result<Option<i32>, String> {
            Ok(self.published.map(|(code, makes)| {
                self.users += makes;
                code
            }))
        }
    }

    impl AsksUser for Fake {
        fn make(&mut self, user: &str) -> Result<i32, String> {
            self.made.push(user.to_owned());
            Ok(self.codes.pop_front().unwrap())
        }
        fn host_user(&self) -> String {
            "Ana Kim".into()
        }
        fn say(&mut self, _: &str) {}
        fn ask(&mut self, question: &str) -> Result<Option<String>, String> {
            assert_eq!(question, "New username [ana_kim]: ");
            self.questions += 1;
            Ok(self.types.pop_front().map(str::to_owned))
        }
    }

    #[test]
    fn l_fr11_the_first_opening_asks_once_and_for_one_distribution_alone() {
        let state = two("once");
        let mut asks = fake(&["bo\n"], &[0]);
        settle(&state, "a", &mut asks).unwrap();
        assert_eq!(own_settings::default_user(&state, "a"), "bo");
        assert!(!is_needed(&state, "a") && is_needed(&state, "b"));
        settle(&state, "a", &mut asks).unwrap();
        assert_eq!((asks.questions, asks.made), (1, vec!["bo".to_owned()]));
        // Enter alone takes the name that is offered.
        let mut asks = fake(&["\n"], &[0]);
        settle(&state, "b", &mut asks).unwrap();
        assert_eq!(own_settings::default_user(&state, "b"), "ana_kim");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr11_a_wrong_or_taken_name_is_asked_for_again() {
        let state = two("again");
        let mut asks = fake(&["Bo\n", "a b\n", "daemon\n", "bo\n"], &[NAME_NOT_TAKEN, 0]);
        settle(&state, "a", &mut asks).unwrap();
        assert_eq!(asks.made, ["daemon", "bo"]);
        assert_eq!(own_settings::default_user(&state, "a"), "bo");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr11_who_gives_up_is_asked_again_the_next_time() {
        let state = two("cancel");
        // At the name, and at the password.
        for mut asks in [fake(&[], &[]), fake(&["bo\n"], &[GIVEN_UP])] {
            assert!(settle(&state, "a", &mut asks).is_err());
            assert!(is_needed(&state, "a"));
            assert_eq!(shown_settings(&state, "a").default_user, None);
        }
        settle(&state, "a", &mut fake(&["bo\n"], &[0])).unwrap();
        let shown = shown_settings(&state, "a");
        assert_eq!(shown.default_user.as_deref(), Some("bo"));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr11_a_distribution_of_before_takes_the_person_it_has_and_else_asks() {
        let state = two("before");
        let mut asks = fake(&[], &[]);
        asks.users += "bo:x:1002:1002::/home/bo:/bin/bash\nana:x:1001:1001::/home/ana:/bin/sh\n";
        settle(&state, "a", &mut asks).unwrap();
        assert_eq!(asks.questions, 0);
        assert_eq!(own_settings::default_user(&state, "a"), "ana");
        // Only root and the system's own.
        let mut asks = fake(&["bo\n"], &[0]);
        settle(&state, "b", &mut asks).unwrap();
        assert_eq!(asks.questions, 1);
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr11_an_imported_one_has_its_files_user_or_root_and_is_not_asked() {
        let state = two("import");
        for id in ["a", "b"] {
            is_imported(&layout::distribution(&state, id)).unwrap();
        }
        let read = Settings {
            default_user: Some("ana".into()),
            ..Settings::default()
        };
        own_settings::keep_first(&state, "a", &read).unwrap();
        let shown = |id| shown_settings(&state, id).default_user;
        assert_eq!(shown("a").as_deref(), Some("ana"));
        assert_eq!(shown("b").as_deref(), Some("root"));
        for id in ["a", "b"] {
            settle(&state, id, &mut fake(&[], &[])).unwrap();
        }
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr26_a_publishers_command_makes_the_first_user_who_has_every_later_shell() {
        let state = two("published");
        for id in ["a", "b"] {
            let found = publisher::Found {
                publisher: publisher::Publisher {
                    first_user: Some("/usr/lib/own.sh".into()),
                    uid: Some(1003),
                    ..publisher::Publisher::default()
                },
                ..publisher::Found::default()
            };
            publisher::keep(&layout::distribution(&state, id), &found).unwrap();
        }
        // It failed, or said that it did not and made nobody of that number.
        const OTHER: &str = "ana:x:1001:1001::/home/ana:/bin/sh\n";
        for published in [(1, ""), (0, OTHER)] {
            let mut asks = fake(&[], &[]);
            asks.published = Some(published);
            assert!(settle(&state, "a", &mut asks).is_err());
            assert!(is_needed(&state, "a"));
        }
        let mut asks = fake(&[], &[]);
        asks.users += OTHER;
        asks.published = Some((0, "bo:x:1003:1003::/home/bo:/bin/bash\n"));
        settle(&state, "a", &mut asks).unwrap();
        assert_eq!((asks.questions, asks.made.len()), (0, 0));
        assert_eq!(own_settings::default_user(&state, "a"), "bo");
        assert!(!is_needed(&state, "a"));
        // The settings app has the name and the password already, and there is no terminal to ask in.
        let mut asks = fake(&["bo\n"], &[0]);
        settle(&state, "b", &mut asks).unwrap();
        assert_eq!(asks.made, ["bo"]);
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn l_fr26_without_a_number_the_user_is_the_first_person_or_root() {
        let users = "root:x:0:0:root:/root:/bin/bash\nsync:x:1000:0::/:/bin/sync\n";
        assert_eq!(by_number(users, None).as_deref(), Some("root"));
        assert_eq!(by_number(users, Some(1000)), None);
        let users = format!("{users}bo:x:1001:1001::/home/bo:/bin/sh\n");
        assert_eq!(by_number(&users, None).as_deref(), Some("bo"));
        assert_eq!(by_number(&users, Some(0)).as_deref(), Some("root"));
    }

    #[test]
    fn l_fr11_whoever_comes_meanwhile_waits_until_the_user_is_there() {
        let state = two("wait");
        let held = hold(&state, "a").unwrap();
        // Another distribution is another question.
        wait(&state, "b").unwrap();
        let (tells, told) = std::sync::mpsc::channel();
        let waits = {
            let state = state.clone();
            std::thread::spawn(move || {
                tells.send(()).unwrap();
                wait(&state, "a").unwrap();
                own_settings::default_user(&state, "a")
            })
        };
        told.recv().unwrap();
        choose(&state, "a", "ana").unwrap();
        drop(held);
        assert_eq!(waits.join().unwrap(), "ana");
        std::fs::remove_dir_all(state).unwrap();
    }
}
