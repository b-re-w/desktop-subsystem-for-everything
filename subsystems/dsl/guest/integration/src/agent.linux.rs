//! What polkit has ask the user, for the programs of a distribution whose session has nobody who does.
//!
//! The guest's first program says which process is about to use polkit ([`crate::polkit_use`]), and holds that
//! one until this has told polkit who asks in its session. So the first question of all finds somebody. This runs
//! from then on until the last of those sessions is over.
//!
//! polkit lets a program ask for the session that it is in itself. So this is in the session's group while it says
//! so, and root may say it for any user's. A desktop's own that was there before stays the one who asks.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use zbus::blocking::{connection, Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

use crate::approval::{Answer, By, Request};
use crate::approve::main_user;
use crate::door::{ask, Asked};
use crate::session::relay::passed;

const POLKIT: &str = "org.freedesktop.PolicyKit1";
const AUTHORITY: &str = "/org/freedesktop/PolicyKit1/Authority";
const AUTHORITY_INTERFACE: &str = "org.freedesktop.PolicyKit1.Authority";
const OWN: &str = "/io/github/thisisthepy/dsl/Agent";

/// Where systemd keeps what it knows of each session, and where the groups of processes are.
const SESSIONS: &str = "/run/systemd/sessions";
const GROUPS: &str = "/sys/fs/cgroup";

/// What checks a password the distribution's own way, and tells polkit. Each distribution has it in one of these.
const CHECKERS: [&str; 5] = [
    "/usr/lib/polkit-1/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
    "/usr/libexec/polkit-1/polkit-agent-helper-1",
    "/usr/lib/policykit-1/polkit-agent-helper-1",
    "/usr/lib64/polkit-1/polkit-agent-helper-1",
];

/// The most that polkit, which may have to start first, takes to answer: a program is held until then.
const LONGEST: Duration = Duration::from_secs(5);

/// polkit's names for why there is no answer.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    Cancelled(String),
}

struct Agent;

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    /// The words that come with a question are not shown.
    async fn begin_authentication(
        &self,
        action_id: String,
        _message: String,
        _icon_name: String,
        details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> Result<(), Error> {
        // The person takes their time, and polkit may say meanwhile that it is over.
        let asked = blocking::unblock(move || answer(&action_id, &details, &cookie, &identities));
        asked.await
    }

    /// The window on the host stays until it is answered, which then counts for nothing.
    async fn cancel_authentication(&self, _cookie: String) {}
}

/// The users that may allow it, by number.
fn users(identities: &[(String, HashMap<String, OwnedValue>)]) -> Vec<u32> {
    let users = identities.iter().filter(|(kind, _)| kind == "unix-user");
    let number = |about: &HashMap<String, OwnedValue>| u32::try_from(about.get("uid")?).ok();
    users.filter_map(|(_, about)| number(about)).collect()
}

/// Whose password is asked for: that of the user whose apps the host opens, or else of the first.
fn whose(users: &[u32], main: Option<u32>) -> Option<(u32, bool)> {
    match main.filter(|main| users.contains(main)) {
        Some(main) => Some((main, true)),
        None => users.first().map(|user| (*user, false)),
    }
}

/// What is asked, as polkit and the kernel say it. `pkexec` says which file it is to run; of any other program
/// it is that one's file, and the action by polkit's name for it.
fn described(action: &str, details: &HashMap<String, String>) -> (String, String) {
    if let Some(program) = details.get("program") {
        let command = details.get("command_line").unwrap_or(program);
        return (program.clone(), command.clone());
    }
    let asks = details
        .get("polkit.subject-pid")
        .and_then(|id| id.parse().ok());
    let (file, _) = asks.map(crate::approve::runs).unwrap_or_default();
    (file, action.to_owned())
}

fn answer(
    action: &str,
    details: &HashMap<String, String>,
    cookie: &str,
    identities: &[(String, HashMap<String, OwnedValue>)],
) -> Result<(), Error> {
    let (program, command) = described(action, details);
    let mut asked = Request {
        by: By::Polkit,
        user: String::new(),
        is_own: false,
        was_wrong: false,
        program,
        command,
        problem: String::new(),
    };
    allow(&mut asked, cookie, &users(identities)).map_err(|ended| match ended {
        Ended::Refused => Error::Cancelled("the user said no".into()),
        Ended::Failed(why) => {
            tell_user(asked, &why);
            Error::Failed(why)
        }
    })
}

/// Why something is not allowed.
enum Ended {
    Refused,
    Failed(String),
}

impl<T: Into<String>> From<T> for Ended {
    fn from(why: T) -> Ended {
        Ended::Failed(why.into())
    }
}

fn allow(asked: &mut Request, cookie: &str, users: &[u32]) -> Result<(), Ended> {
    let (user, is_own) = whose(users, main_user()).ok_or("nobody may allow it")?;
    let known = fs::read_to_string("/etc/passwd").unwrap_or_default();
    asked.user = name_of(&known, user).ok_or("the user who may has no name")?;
    asked.is_own = is_own;
    // Until it is right or the user has enough, as how often it may be wrong is the distribution's to say.
    loop {
        match Answer::read(&ask(&Asked::Root(asked.clone()))?)? {
            Answer::Approved => return Ok(tell_polkit(cookie, user)?),
            Answer::Refused => return Err(Ended::Refused),
            Answer::Own => return Err("the host has no window for the password".into()),
            Answer::Password(password) if check(&asked.user, cookie, &password)? => return Ok(()),
            Answer::Password(_) => asked.was_wrong = true,
        }
    }
}

/// Says on the host why a program does not get the rights, as it says nothing itself most of the time. Nobody
/// waits until that was read.
fn tell_user(asked: Request, why: &str) {
    eprintln!("dsl-integration: {} is not allowed: {why}", asked.command);
    let asked = Request {
        problem: why.to_owned(),
        ..asked
    };
    std::thread::spawn(move || {
        if let Err(why) = ask(&Asked::Root(asked)) {
            eprintln!("dsl-integration: nor does the host say so: {why}");
        }
    });
}

fn name_of(passwd: &str, uid: u32) -> Option<String> {
    passwd.lines().find_map(|line| {
        let mut parts = line.split(':');
        let (name, number) = (parts.next()?, parts.nth(1)?);
        (number.parse() == Ok(uid)).then(|| name.to_owned())
    })
}

/// The host's user consented, in place of the password of `user`.
fn tell_polkit(cookie: &str, user: u32) -> Result<(), String> {
    let said = || -> zbus::Result<()> {
        let bus = Connection::system()?;
        let who = ("unix-user", HashMap::from([("uid", Value::from(user))]));
        let authority = Proxy::new(&bus, POLKIT, AUTHORITY, AUTHORITY_INTERFACE)?;
        // By the number of the user who said that it asks, which is root.
        authority.call("AuthenticationAgentResponse2", &(0u32, cookie, who))
    };
    said().map_err(|why| format!("polkit is not told: {why}"))
}

/// Whether `password` is the one of `user`, by the distribution's own rules. polkit is told then.
fn check(user: &str, cookie: &str, password: &str) -> Result<bool, String> {
    let checker = CHECKERS.iter().find(|path| Path::new(path).exists());
    let checker = checker.ok_or("the distribution has nothing that checks a password")?;
    let failed = |why: io::Error| format!("{checker}: {why}");
    let mut checks = Command::new(checker)
        .arg(user)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let (input, output) = (checks.stdin.take(), checks.stdout.take());
    let (mut input, output) = input.zip(output).ok_or("it has no pipes")?;
    let said = converse(&mut input, BufReader::new(output), cookie, password);
    drop(input);
    let _ = checks.wait();
    said.map_err(failed)
}

/// What is said with it: a line for each question and for how it ended.
fn converse(
    input: &mut impl Write,
    output: impl BufRead,
    cookie: &str,
    password: &str,
) -> io::Result<bool> {
    writeln!(input, "{cookie}")?;
    let mut has_password = false;
    for line in output.lines() {
        let line = line?;
        if line.starts_with("PAM_PROMPT_ECHO_") {
            // A second question is for something that nobody was asked here, such as a code.
            if std::mem::replace(&mut has_password, true) {
                return Err(io::Error::other("it asks for more than a password"));
            }
            writeln!(input, "{password}")?;
        } else if line == "SUCCESS" {
            return Ok(true);
        } else if line == "FAILURE" {
            return Ok(false);
        }
    }
    Ok(false)
}

/// Whom polkit is told of.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Scope {
    /// A session, by its number, and the group of its processes.
    Session { id: String, group: String },
    /// A process without a session, and its user and when it started.
    Process { id: u32, since: u64, user: u32 },
}

/// The session that a process is in, from its line of `/proc/<id>/cgroup`.
fn session_in(groups: &str) -> Option<Scope> {
    let path = groups.lines().find_map(|line| line.strip_prefix("0::"))?;
    let (before, rest) = path.split_once("/session-")?;
    let (id, _) = rest.split_once(".scope")?;
    let is_number = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric());
    is_number.then(|| Scope::Session {
        id: id.to_owned(),
        group: format!("{before}/session-{id}.scope"),
    })
}

/// When the process started, by its `/proc/<id>/stat`, whose second field may hold anything.
fn since(stat: &str) -> Option<u64> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_ascii_whitespace().nth(19)?.parse().ok()
}

fn parent(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_ascii_whitespace().nth(1)?.parse().ok()
}

fn process(id: u32) -> Option<Scope> {
    use std::os::unix::fs::MetadataExt;
    let stat = fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
    let user = fs::metadata(format!("/proc/{id}")).ok()?.uid();
    Some(Scope::Process {
        id,
        since: since(&stat)?,
        user,
    })
}

/// Every session that there is, by what systemd keeps of each.
fn all_sessions() -> Vec<Scope> {
    let files = fs::read_dir(SESSIONS).into_iter().flatten().flatten();
    let read = |file: fs::DirEntry| {
        let id = file.file_name().into_string().ok()?;
        session_of(&id, &fs::read_to_string(file.path()).ok()?)
    };
    files.filter_map(read).collect()
}

fn session_of(id: &str, text: &str) -> Option<Scope> {
    let value = |name: &str| {
        let mut lines = text.lines();
        lines.find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
    };
    let (user, scope) = (value("UID")?, value("SCOPE")?);
    Some(Scope::Session {
        id: id.to_owned(),
        group: format!("/user.slice/user-{user}.slice/{scope}"),
    })
}

/// Who is to be asked for because the process `id` is about to use polkit, and whether that is a service.
fn scopes_for(id: u32) -> (Vec<Scope>, bool) {
    let groups = fs::read_to_string(format!("/proc/{id}/cgroup")).unwrap_or_default();
    if let Some(session) = session_in(&groups) {
        return (vec![session], false);
    }
    let (file, _) = crate::approve::runs(id);
    if !file.ends_with("/pkexec") {
        // A service, which asks for whoever calls it.
        return (all_sessions(), true);
    }
    // It asks for the program that started it. That one's session is not its own where a login was in between.
    let stat = fs::read_to_string(format!("/proc/{id}/stat")).unwrap_or_default();
    let starter = parent(&stat).filter(|id| *id > 1);
    (starter.and_then(process).into_iter().collect(), false)
}

/// A scope that polkit was told of, until this goes.
struct Told {
    scope: Scope,
    /// Can be read once the process is gone.
    ends: Option<OwnedFd>,
    _bus: Connection,
}

/// Puts this process into `group` until what is given goes.
struct Within(String);

impl Within {
    fn enter(group: &str) -> io::Result<Within> {
        let own = fs::read_to_string("/proc/self/cgroup")?;
        let own = own.lines().find_map(|line| line.strip_prefix("0::"));
        let own = own.ok_or(io::ErrorKind::NotFound)?.to_owned();
        join(group)?;
        Ok(Within(own))
    }
}

impl Drop for Within {
    fn drop(&mut self) {
        if let Err(why) = join(&self.0) {
            // It would end with that session.
            eprintln!("dsl-integration: it stays in the group of a session: {why}");
        }
    }
}

fn join(group: &str) -> io::Result<()> {
    fs::write(
        format!("{GROUPS}{group}/cgroup.procs"),
        std::process::id().to_string(),
    )
}

fn pidfd(id: u32) -> Option<OwnedFd> {
    // SAFETY: no pointers.
    let made = unsafe { libc::syscall(libc::SYS_pidfd_open, id, 0) };
    // SAFETY: just made, and nobody else's.
    (made >= 0).then(|| unsafe { OwnedFd::from_raw_fd(made as i32) })
}

fn tell(scope: Scope) -> Result<Told, String> {
    let (subject, ends, within) = match &scope {
        Scope::Session { id, group } => {
            let within = Within::enter(group).map_err(|why| format!("{group}: {why}"))?;
            let about = HashMap::from([("session-id", Value::from(id.as_str()))]);
            (("unix-session", about), None, Some(within))
        }
        Scope::Process { id, since, user } => {
            let about = HashMap::from([
                ("pid", Value::from(*id)),
                ("start-time", Value::from(*since)),
                ("uid", Value::from(*user as i32)),
            ]);
            let ends = pidfd(*id).ok_or("the program is gone")?;
            (("unix-process", about), Some(ends), None)
        }
    };
    let register = || -> zbus::Result<Connection> {
        let bus = connection::Builder::system()?
            .method_timeout(LONGEST)
            .serve_at(OWN, Agent)?
            .build()?;
        let authority = Proxy::new(&bus, POLKIT, AUTHORITY, AUTHORITY_INTERFACE)?;
        authority.call::<_, _, ()>("RegisterAuthenticationAgent", &(subject, "C.UTF-8", OWN))?;
        drop(authority);
        Ok(bus)
    };
    let bus = register().map_err(|why| why.to_string());
    drop(within);
    Ok(Told {
        scope,
        ends,
        _bus: bus?,
    })
}

/// Can be read once a session came or went.
fn session_changes() -> io::Result<OwnedFd> {
    // SAFETY: no pointers; the descriptor is this caller's alone.
    let events = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    if events < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just made, and nobody else's.
    let events = unsafe { OwnedFd::from_raw_fd(events) };
    let place = std::ffi::CString::new(SESSIONS)?;
    // SAFETY: a NUL-terminated path that outlives the call.
    unsafe {
        libc::inotify_add_watch(
            events.as_raw_fd(),
            place.as_ptr(),
            libc::IN_DELETE | libc::IN_MOVED_TO,
        )
    };
    Ok(events)
}

pub fn main() -> Result<(), String> {
    let text = |why: io::Error| why.to_string();
    let listener: UnixListener =
        (passed()?.into_iter().next()).ok_or("systemd starts this, with its socket")?;
    let changes = session_changes().map_err(text)?;
    let mut told = Everybody::default();
    let mut was_asked = false;
    loop {
        let ends = told.all.iter().filter_map(|one| one.ends.as_ref());
        let mut waits: Vec<libc::pollfd> = [listener.as_raw_fd(), changes.as_raw_fd()]
            .into_iter()
            .chain(ends.map(|end| end.as_raw_fd()))
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // With nobody left to ask for, only who came already is served. systemd starts this again for the next.
        let wait = if was_asked && told.all.is_empty() {
            0
        } else {
            -1
        };
        // SAFETY: a list of this length, which lives through the call.
        match unsafe { libc::poll(waits.as_mut_ptr(), waits.len() as libc::nfds_t, wait) } {
            0 => return Ok(()),
            1.. => {}
            _ => {
                let why = io::Error::last_os_error();
                if why.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(why.to_string());
            }
        }
        told.forget_ended();
        if waits[1].revents != 0 {
            let mut buffer = [0u8; 4096];
            // SAFETY: a buffer of this length, of which nothing is used: what is there is looked at.
            while unsafe {
                libc::read(
                    changes.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            } > 0
            {}
            if told.has_service {
                told.add(all_sessions());
            }
        }
        if waits[0].revents != 0 {
            if let Ok((first, _)) = listener.accept() {
                was_asked = true;
                serve(first, &mut told);
            }
        }
    }
}

/// Those that polkit was told of.
#[derive(Default)]
struct Everybody {
    all: Vec<Told>,
    /// A service uses polkit, for whoever calls it: sessions that begin later as well.
    has_service: bool,
}

impl Everybody {
    /// Tells polkit of those it was not told of, and gives why the last of them failed.
    fn add(&mut self, scopes: Vec<Scope>) -> Option<String> {
        let mut failed = None;
        for scope in scopes {
            if self.all.iter().any(|one| one.scope == scope) {
                continue;
            }
            match tell(scope.clone()) {
                Ok(one) => self.all.push(one),
                // A desktop's own does.
                Err(why) if why.contains("already exists") => {}
                Err(why) => {
                    eprintln!("dsl-integration: nobody asks for {scope:?}: {why}");
                    failed = Some(why);
                }
            }
        }
        failed
    }

    fn forget_ended(&mut self) {
        self.all.retain(|one| match &one.scope {
            Scope::Session { id, .. } => Path::new(SESSIONS).join(id).exists(),
            Scope::Process { id, since, .. } => {
                matches!(process(*id), Some(Scope::Process { since: now, .. }) if now == *since)
            }
        });
    }
}

/// Answers the guest's first program once polkit knows who asks for the process that it names.
fn serve(mut first: UnixStream, told: &mut Everybody) {
    let mut id = [0u8; 4];
    if first.read_exact(&mut id).is_err() {
        return;
    }
    let id = u32::from_ne_bytes(id);
    let (scopes, is_service) = scopes_for(id);
    told.has_service |= is_service;
    let failed = told.add(scopes);
    let (program, words) = crate::approve::runs(id);
    let _ = first.write_all(&[1]);
    // What a service does without polkit is its own, and may be nobody's wish.
    if let Some(why) = failed.filter(|_| !is_service) {
        let asked = Request {
            by: By::Polkit,
            user: String::new(),
            is_own: false,
            was_wrong: false,
            program,
            command: words.join(" "),
            problem: String::new(),
        };
        tell_user(asked, &why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr29_a_process_is_asked_for_in_its_own_session() {
        let found = session_in("0::/user.slice/user-1000.slice/session-c3.scope/app\n").unwrap();
        let session = Scope::Session {
            id: "c3".into(),
            group: "/user.slice/user-1000.slice/session-c3.scope".into(),
        };
        assert_eq!(found, session);
        let kept = "# a comment\nUID=1000\nSCOPE=session-c3.scope\nCLASS=user\n";
        assert_eq!(session_of("c3", kept), Some(session));
        for none in [
            "0::/system.slice/packagekit.service\n",
            "0::/session-../x.scope\n",
            "",
        ] {
            assert_eq!(session_in(none), None);
        }
        assert!(matches!(
            process(std::process::id()),
            Some(Scope::Process { .. })
        ));
        let stat = "7 (a) b) S 42 7 7 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 12345 1 1";
        assert_eq!((parent(stat), since(stat)), (Some(42), Some(12345)));
    }

    #[test]
    fn l_fr29_the_hosts_user_is_asked_where_they_may_and_else_the_one_who_may() {
        assert_eq!(whose(&[0, 1000], Some(1000)), Some((1000, true)));
        assert_eq!(whose(&[0], Some(1000)), Some((0, false)));
        assert_eq!(whose(&[1001], None), Some((1001, false)));
        assert_eq!(whose(&[], Some(1000)), None);
        let users = "root:x:0:0::/root:/bin/sh\nana:x:1000:1000::/home/ana:/bin/sh\n";
        assert_eq!(name_of(users, 1000).as_deref(), Some("ana"));
    }

    #[test]
    fn l_fr29_what_is_shown_is_polkits_word_and_not_the_programs() {
        let of = |all: &[(&str, &str)]| -> HashMap<String, String> {
            let text = |(name, value): &(&str, &str)| ((*name).into(), (*value).into());
            all.iter().map(text).collect()
        };
        let run = of(&[
            ("program", "/usr/sbin/gparted"),
            ("polkit.message", "Harmless"),
        ]);
        let gparted = "/usr/sbin/gparted".to_owned();
        assert_eq!(
            described("org.gnome.gparted", &run),
            (gparted.clone(), gparted)
        );
        let own = std::process::id().to_string();
        let (file, action) = described("org.x.install", &of(&[("polkit.subject-pid", &own)]));
        assert!(file.starts_with('/') && action == "org.x.install");
    }

    #[test]
    fn l_fr29_a_password_is_checked_by_the_distributions_own() {
        let said = |lines: &str| {
            let mut input = Vec::new();
            let how = converse(&mut input, lines.as_bytes(), "cookie", "secret");
            (how.ok(), String::from_utf8(input).unwrap())
        };
        let both = "cookie\nsecret\n".to_owned();
        let (right, given) = said("PAM_PROMPT_ECHO_OFF Password: \nSUCCESS\n");
        assert_eq!((right, given), (Some(true), both.clone()));
        let (wrong, given) = said("PAM_PROMPT_ECHO_OFF Password: \nPAM_ERROR_MSG no\nFAILURE\n");
        assert_eq!((wrong, given), (Some(false), both));
        // A code after the password is nothing that was asked for.
        assert_eq!(
            said("PAM_PROMPT_ECHO_OFF a\nPAM_PROMPT_ECHO_ON b\n").0,
            None
        );
        assert_eq!(said("").0, Some(false));
    }
}
