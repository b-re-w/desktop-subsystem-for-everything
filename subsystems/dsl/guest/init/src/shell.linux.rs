//! A shell in a distribution for the host's terminal.
//!
//! The service asks for it over the first program's connection. A process of its own then opens a
//! connection for this shell alone (`/dev/host-dsl-shell`), enters the distribution and carries
//! the bytes until the shell ends or the host's side leaves: the first process never waits for a
//! shell, and one that writes faster than its terminal takes holds up nothing else.
//!
//! What the shell is like is as `wsl.exe` has it: the user's login shell when no command is given,
//! and otherwise the same shell run for that command, in the folder the host names. The user is the
//! one the host names, with the groups the distribution has them in.

use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use dsl_base_protocol::settings::ROOT;
use dsl_base_protocol::types::{OpenShell, ShellOpened};
use dsl_base_protocol::{Body, SHELL_LINK};
use dsl_integration::open::here;
use dsx_protocol::host_api::types::{self, envelope};
use dsx_shell::{Said, NOT_STARTED};
use dsx_transport::{host_link, Connection, TransportError};

use crate::sys::{self, fail};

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
    let (account, not_them) = Account::asked(&users, asked)?;
    let groups = fs::read_to_string("/etc/group").unwrap_or_default();
    let ids = Ids {
        uid: account.uid,
        gid: account.gid,
        groups: groups_of(&groups, account.name, account.gid),
    };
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
    let (folder, not_there) = account.folder(asked, &mounts)?;
    for why in [not_them, not_there].into_iter().flatten() {
        let end = if asked.pty { "\r\n" } else { "\n" };
        let data = format!("dsl: {why}{end}").into_bytes();
        say(Said::Output { data, stderr: true })?;
    }
    let cells = |count: u32| u16::try_from(count).unwrap_or(u16::MAX);
    let terminal = (asked.pty).then(|| (cells(asked.rows), cells(asked.cols)));
    let mut command = account.command(asked, language(), &folder);
    // SAFETY: it makes system calls alone, and takes no memory.
    unsafe { command.pre_exec(move || ids.take()) };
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
    uid: libc::uid_t,
    gid: libc::gid_t,
    home: &'a str,
    shell: &'a str,
}

impl<'a> Account<'a> {
    fn find(users: &'a str, name: &str) -> Option<Account<'a>> {
        users.lines().find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let [found, _, uid, gid, _, home, shell] = fields[..] else {
                return None;
            };
            let or = |given: &'a str, otherwise| if given.is_empty() { otherwise } else { given };
            if found != name {
                return None;
            }
            Some(Account {
                name: found,
                uid: uid.parse().ok()?,
                gid: gid.parse().ok()?,
                home: or(home, "/"),
                shell: or(shell, "/bin/sh"),
            })
        })
    }

    /// The user the host asked for, or root with why it is not them, when that will do.
    fn asked(users: &'a str, asked: &OpenShell) -> io::Result<(Account<'a>, Option<String>)> {
        if let Some(account) = Account::find(users, &asked.user) {
            return Ok((account, None));
        }
        let why = format!("the distribution has no user {}", asked.user);
        match Account::find(users, ROOT).filter(|_| asked.user_or_root) {
            Some(root) => Ok((root, Some(format!("the shell is root's: {why}")))),
            None => Err(io::Error::other(why)),
        }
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
            .env("PATH", PATH)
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

/// The groups that `groups`, the distribution's `/etc/group`, has the user `name` in, with the
/// user's own first.
fn groups_of(groups: &str, name: &str, own: libc::gid_t) -> Vec<libc::gid_t> {
    let others = groups.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        let [_, _, gid, members] = fields[..] else {
            return None;
        };
        let gid: libc::gid_t = gid.parse().ok()?;
        let has = members.split(',').any(|member| member.trim() == name);
        (has && gid != own).then_some(gid)
    });
    [own].into_iter().chain(others).collect()
}

/// Whom the kernel takes the shell for.
struct Ids {
    uid: libc::uid_t,
    gid: libc::gid_t,
    groups: Vec<libc::gid_t>,
}

impl Ids {
    /// Makes the calling process, a child before it runs the shell, the user's. The kernel is
    /// asked itself: a C library does this for every thread of a process, and this one has none.
    fn take(&self) -> io::Result<()> {
        // SAFETY: plain values, and a list of this length that outlives the call.
        unsafe {
            for fd in 0..3 {
                // The user's own terminal or pipes, which their programs may open by name. Where
                // the kernel has no owner for one, that is all that is missing.
                libc::fchown(fd, self.uid, self.gid);
            }
            let list = (self.groups.len(), self.groups.as_ptr());
            if libc::syscall(libc::SYS_setgroups, list.0, list.1) != 0
                || libc::syscall(libc::SYS_setgid, self.gid) != 0
                || libc::syscall(libc::SYS_setuid, self.uid) != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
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
        assert_eq!((bare.uid, bare.gid), (7, 7));
        assert_eq!(Account::find(users, "nobody"), None);
    }

    #[test]
    fn l_fr11_a_user_has_their_groups_and_one_who_is_gone_is_said() {
        let users = "root:x:0:0:root:/root:/bin/bash\nana:x:1000:1000::/home/ana:/bin/zsh\n";
        let groups = "root:x:0:\nsudo:x:27:bo,ana\nana:x:1000:ana\nvideo:x:44:anna\nodd:x:y:ana\n";
        assert_eq!(groups_of(groups, "ana", 1000), [1000, 27]);
        assert_eq!(groups_of("", "root", 0), [0]);
        let mut asked = OpenShell {
            user: "ana".into(),
            ..OpenShell::default()
        };
        let (ana, why) = Account::asked(users, &asked).unwrap();
        assert_eq!((ana.name, ana.shell, why), ("ana", "/bin/zsh", None));
        asked.user = "gone".into();
        assert!(Account::asked(users, &asked).is_err());
        asked.user_or_root = true;
        let (root, why) = Account::asked(users, &asked).unwrap();
        assert_eq!(root.uid, 0);
        assert!(why.unwrap().contains("no user gone"));
    }

    #[test]
    fn l_fr6_a_shell_with_no_command_is_the_users_login_shell() {
        let root = Account {
            name: "root",
            uid: 0,
            gid: 0,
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
            uid: 0,
            gid: 0,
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
    fn l_fr6_the_language_is_the_distributions() {
        assert_eq!(
            language_in("# set\nLANG=\"ko_KR.UTF-8\"\n").as_deref(),
            Some("ko_KR.UTF-8")
        );
        assert_eq!(language_in("LC_TIME=C\n"), None);
    }
}
