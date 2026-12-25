//! A shell in a distribution for the host's terminal.
//!
//! The service asks for it over the first program's connection. A process of its own then opens a
//! connection for this shell alone (`/dev/host-dsl-shell`), enters the distribution and carries
//! the bytes until the shell ends or the host's side leaves: the first process never waits for a
//! shell, and one that writes faster than its terminal takes holds up nothing else.
//!
//! What the shell is like is as `wsl.exe` has it: the user's login shell when no command is given,
//! and otherwise the same shell run for that command, in the folder the host names.

use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use dsl_base_protocol::types::{OpenShell, ShellOpened};
use dsl_base_protocol::{Body, SHELL_LINK};
use dsl_integration::open::here;
use dsl_run_protocol::PATHS;
use dsx_protocol::host_api::types::{self, envelope};
use dsx_shell::{Said, NOT_STARTED};
use dsx_transport::{host_link, Connection, TransportError};

use crate::sys::{self, fail};

/// Whose shell it is, as `/etc/passwd` of the distribution names them.
const USER: &str = "root";

const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/games:\
                    /usr/local/games";

/// Starts the process that runs the shell the service asked for, in the distribution whose first
/// process is `systemd`, and gives its number. It ends with an error only when it could not reach
/// the host; everything else that fails it tells the host itself.
pub fn open(
    asked: &OpenShell,
    systemd: libc::pid_t,
    signals: &sys::Signals,
) -> io::Result<libc::pid_t> {
    let pid = sys::fork()?;
    if pid != 0 {
        return Ok(pid);
    }
    signals.restore();
    // The connections of the first process are not this one's.
    sys::close_all();
    let done = reach(asked.shell).and_then(|(mut host, waits)| {
        // Nothing below comes back but an error: the process ends with the shell.
        let why = enter(systemd)
            .and_then(|()| run(&mut *host, &waits, asked))
            .err();
        let why = why.map(|why| format!("the shell did not start: {why}"));
        send(
            |frame| host.send(frame),
            exited(NOT_STARTED, why.unwrap_or_default()),
        )?;
        // The host closes the connection once it has all of it.
        while !matches!(host.recv(None), Err(why) if why != TransportError::Timeout) {}
        Ok(())
    });
    if let Err(why) = &done {
        sys::say(&format!("dsl-init: a shell: {why}"));
    }
    std::process::exit(i32::from(done.is_err()));
}

/// The connection of the shell `number`, and its descriptor once more to wait for its end with.
fn reach(number: u64) -> io::Result<(Box<dyn Connection>, std::os::fd::OwnedFd)> {
    let link = host_link::link(SHELL_LINK)?.ok_or(io::ErrorKind::NotFound)?;
    let waits = link.try_clone()?;
    let mut host = host_link::framed(link);
    let opened = Body::ShellOpened(ShellOpened { shell: number });
    dsl_base_protocol::send(&mut *host, opened).map_err(io::Error::other)?;
    Ok((host, waits))
}

/// Makes this process one of the distribution whose first process is `systemd`.
fn enter(systemd: libc::pid_t) -> io::Result<()> {
    // Its group of processes, so that the distribution's limits hold for the shell too.
    let group = fs::read_to_string(format!("/proc/{systemd}/cgroup"))?;
    let group = group
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .ok_or_else(|| io::Error::other("the distribution has no group of processes"))?;
    fs::write(format!("/sys/fs/cgroup{group}/cgroup.procs"), "0")?;
    let kinds = libc::CLONE_NEWNS
        | libc::CLONE_NEWUTS
        | libc::CLONE_NEWIPC
        | libc::CLONE_NEWPID
        | libc::CLONE_NEWCGROUP;
    let process = sys::open_process(systemd)?;
    // SAFETY: an open descriptor of a process, whose namespaces of these kinds this one enters.
    if unsafe { libc::setns(process.as_raw_fd(), kinds) } != 0 {
        return Err(fail("entering the distribution"));
    }
    // A process has its number for good, so the distribution's process is a child of this one.
    match sys::fork()? {
        0 => std::env::set_current_dir("/"),
        _ => std::process::exit(0),
    }
}

/// Runs the shell to its end, or until the host's side leaves.
fn run(
    host: &mut dyn Connection,
    waits: &std::os::fd::OwnedFd,
    asked: &OpenShell,
) -> io::Result<()> {
    use std::os::fd::AsFd;

    let users = fs::read_to_string("/etc/passwd")?;
    let account = Account::find(&users, USER)
        .ok_or_else(|| io::Error::other(format!("the distribution has no user {USER}")))?;
    let sender = host
        .try_clone_sender()
        .ok_or_else(|| io::Error::other("the connection cannot send while it receives"))?;
    let sender = Mutex::new(sender);
    let say = move |said| {
        let body = match said {
            Said::Output { data, stderr } => {
                envelope::Body::ShellOutput(types::ShellOutput { data, stderr })
            }
            Said::Exited(code) => exited(code, String::new()),
        };
        let mut sender = sender.lock().unwrap_or_else(PoisonError::into_inner);
        send(|frame| sender.send(frame), body)
    };
    // The distribution's mounts, where the folders of the host have their places.
    let mounts = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let (folder, why) = account.folder(asked, &mounts)?;
    if let Some(why) = why {
        let end = if asked.pty { "\r\n" } else { "\n" };
        let data = format!("dsl: {why}{end}").into_bytes();
        say(Said::Output { data, stderr: true })?;
    }
    let cells = |count: u32| u16::try_from(count).unwrap_or(u16::MAX);
    let terminal = (asked.pty).then(|| (cells(asked.rows), cells(asked.cols)));
    let command = account.command(asked, language(), &folder);
    let mut shell = dsx_shell::start(command, terminal, say)?;
    loop {
        let frame = match host.recv(None) {
            Ok(frame) => frame,
            Err(TransportError::Timeout) => continue,
            Err(TransportError::Closed) => break,
            Err(why) => {
                eprintln!("dsl-init: a shell lost the host's side: {why}");
                break;
            }
        };
        let taken = match dsx_protocol::host_api::decode(&frame).map(|envelope| envelope.body) {
            Ok(Some(envelope::Body::ShellInput(input))) => {
                shell.write(&input.data, Some(waits.as_fd()))
            }
            Ok(Some(envelope::Body::ShellInputEnd(_))) => shell.end_input(Some(waits.as_fd())),
            // One that ended meanwhile has no size.
            Ok(Some(envelope::Body::ShellResize(size))) => {
                let _ = shell.resize(cells(size.rows), cells(size.cols));
                Ok(())
            }
            _ => Ok(()),
        };
        if taken.is_err() {
            break;
        }
    }
    // The host's side left: after the shell's end, or its terminal was closed.
    shell.hang_up();
    std::process::exit(0);
}

fn exited(exit_code: i32, error: String) -> envelope::Body {
    envelope::Body::ShellExited(types::ShellExited { exit_code, error })
}

fn send(
    mut to: impl FnMut(&[u8]) -> Result<(), TransportError>,
    body: envelope::Body,
) -> io::Result<()> {
    let envelope = types::Envelope { body: Some(body) };
    to(&dsx_protocol::host_api::encode(&envelope)).map_err(io::Error::other)
}

/// A user of the distribution.
#[derive(Debug, PartialEq, Eq)]
struct Account<'a> {
    name: &'a str,
    home: &'a str,
    shell: &'a str,
}

impl<'a> Account<'a> {
    fn find(users: &'a str, name: &str) -> Option<Account<'a>> {
        users.lines().find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let [found, _, _, _, _, home, shell] = fields[..] else {
                return None;
            };
            let or = |given: &'a str, otherwise| if given.is_empty() { otherwise } else { given };
            (found == name).then_some(Account {
                name: found,
                home: or(home, "/"),
                shell: or(shell, "/bin/sh"),
            })
        })
    }

    /// The folder the shell starts in, and why it is the home instead of the one asked for. An
    /// error when that one is not there and no other will do.
    fn folder(&self, asked: &OpenShell, mounts: &str) -> io::Result<(String, Option<String>)> {
        let home = self.home.trim_end_matches('/');
        let named = match asked.folder.as_str() {
            "" | "~" => return Ok((self.home_or_root().to_owned(), None)),
            folder => match folder.strip_prefix("~/") {
                Some(below) => format!("{home}/{below}"),
                None => here(folder, mounts),
            },
        };
        if Path::new(&named).is_dir() {
            return Ok((named, None));
        }
        let why = format!("the distribution has no folder {named}");
        if !asked.folder_or_home {
            return Err(io::Error::other(why));
        }
        let why = format!("the shell opens in your home folder: {why}");
        Ok((self.home_or_root().to_owned(), Some(why)))
    }

    fn home_or_root(&self) -> &'a str {
        if Path::new(self.home).is_dir() {
            self.home
        } else {
            "/"
        }
    }

    /// The user's login shell, or what was asked for, in `folder`.
    fn command(&self, asked: &OpenShell, language: Option<String>, folder: &str) -> Command {
        let mut command = if asked.command.is_empty() {
            let mut shell = Command::new(self.shell);
            let name = self.shell.rsplit('/').next().unwrap_or(self.shell);
            // By this name a shell knows that it is a login shell.
            shell.arg0(format!("-{name}"));
            shell
        } else {
            let mut shell = Command::new(self.shell);
            shell.args(["-c", &asked.command]);
            shell
        };
        command
            .env_clear()
            .env("PATH", path(&fs::read_to_string(PATHS).unwrap_or_default()))
            .env("HOME", self.home)
            .env("USER", self.name)
            .env("LOGNAME", self.name)
            .env("SHELL", self.shell)
            .env("TERM", "xterm-256color")
            .envs(language.map(|language| ("LANG", language)));
        command.current_dir(folder);
        command
    }
}

/// The distribution's own folders of programs first, and then `hosts`, those of the host's.
fn path(hosts: &str) -> String {
    match hosts.trim_end_matches('\n') {
        "" => PATH.to_owned(),
        hosts => format!("{PATH}:{hosts}"),
    }
}

/// The language the distribution is set to.
fn language() -> Option<String> {
    ["/etc/default/locale", "/etc/locale.conf"]
        .into_iter()
        .filter_map(|file| fs::read_to_string(file).ok())
        .find_map(|text| language_in(&text))
}

fn language_in(settings: &str) -> Option<String> {
    let value = settings
        .lines()
        .find_map(|line| line.trim().strip_prefix("LANG="))?;
    let value = value.trim().trim_matches(['"', '\'']);
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr6_the_user_is_as_the_distribution_has_them() {
        let users = "daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n\
                     root:x:0:0:root:/root:/bin/bash\nbare:x:7:7:::\n";
        let root = Account::find(users, "root").unwrap();
        assert_eq!((root.home, root.shell), ("/root", "/bin/bash"));
        let bare = Account::find(users, "bare").unwrap();
        assert_eq!((bare.home, bare.shell), ("/", "/bin/sh"));
        assert_eq!(Account::find(users, "nobody"), None);
    }

    #[test]
    fn l_fr6_a_shell_with_no_command_is_the_users_login_shell() {
        let root = Account {
            name: "root",
            home: "/",
            shell: "/bin/sh",
        };
        let mut asked = OpenShell::default();
        let command = root.command(&asked, Some("C.UTF-8".into()), "/");
        assert_eq!(command.get_program(), "/bin/sh");
        assert_eq!(command.get_args().count(), 0);
        asked.command = "printf '%s %s' \"$HOME\" \"$USER\"".into();
        let said = root.command(&asked, None, "/").output().unwrap();
        assert_eq!(said.stdout, b"/ root");
    }

    #[test]
    fn lfr12_the_shell_starts_in_the_folder_it_is_told() {
        let root = Account {
            name: "root",
            home: "/",
            shell: "/bin/sh",
        };
        let mut asked = OpenShell::default();
        let mounts = "36 25 0:31 / /usr rw - hosted share-1 rw\n";
        let at = |asked: &OpenShell| root.folder(asked, mounts).map(|(folder, _)| folder);
        for (told, there) in [
            ("", "/"),
            ("~", "/"),
            ("~/usr", "/usr"),
            ("/usr/bin", "/usr/bin"),
            ("share-1:bin", "/usr/bin"),
        ] {
            asked.folder = told.into();
            assert_eq!(at(&asked).unwrap(), there, "{told:?}");
        }
        asked.folder = "/no/such/folder".into();
        assert!(at(&asked).is_err());
        asked.folder_or_home = true;
        let (folder, why) = root.folder(&asked, mounts).unwrap();
        assert_eq!(folder, "/");
        assert!(why.unwrap().contains("/no/such/folder"));
    }

    #[test]
    fn l_fr18_the_hosts_path_comes_after_the_distributions() {
        assert_eq!(path("\n"), PATH);
        assert_eq!(path(""), PATH);
        assert_eq!(
            path("/mnt/c/a:/mnt/c/b c\n"),
            format!("{PATH}:/mnt/c/a:/mnt/c/b c")
        );
    }

    #[test]
    fn l_fr6_the_language_is_the_distributions() {
        assert_eq!(
            language_in("# set\nLANG=\"ko_KR.UTF-8\"\n").as_deref(),
            Some("ko_KR.UTF-8")
        );
        assert_eq!(language_in("LC_TIME=C\n"), None);
    }
}
