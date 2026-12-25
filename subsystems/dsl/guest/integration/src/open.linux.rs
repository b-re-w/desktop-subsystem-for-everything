//! Opens an app of the distribution, or its files, for the host. Its systemd starts this program
//! for each request, as root, with the request on its input; it ends when the request is done.

use std::io;
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use dsl_integration_protocol::shares::{DRIVES, FOLDER};
use dsl_integration_protocol::{decode, send, Body, OpenApp, Opened, FILES_LINK};
use dsx_base::desktop_entry::value;
use dsx_files::guest_view::{serve, Places};
use dsx_transport::host_link;

use crate::apps::{data_folders, entries, program, MAX_ENTRY};
use crate::exec::{commands, Target};
use crate::root::Root;
use crate::tree::Tree;
use crate::units::PROGRAM;
use crate::user::{self, User};

/// What runs a command in a terminal window, the first that is installed.
const TERMINALS: [(&str, &[&str]); 7] = [
    ("xdg-terminal-exec", &[]),
    ("x-terminal-emulator", &["-e"]),
    ("gnome-terminal", &["--"]),
    ("konsole", &["-e"]),
    ("kgx", &["-e"]),
    ("foot", &[]),
    ("xterm", &["-e"]),
];

/// Answers the request on this program's input.
pub fn main() -> Result<(), String> {
    let input = io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|error| error.to_string())?;
    let mut connection = host_link::framed(input);
    let frame = connection.recv(None).map_err(|error| error.to_string())?;
    match decode(&frame)? {
        Some(Body::OpenApp(asked)) => {
            let request = asked.request;
            let error = open(&asked).err().unwrap_or_default();
            send(&mut *connection, Body::Opened(Opened { request, error }))
        }
        Some(Body::ServeFiles(asked)) => {
            drop(connection);
            files(&asked.distribution, &asked.user)
        }
        _ => Err("the request is not one this program knows".into()),
    }
}

fn open(asked: &OpenApp) -> Result<(), String> {
    let tree = Root::open(Path::new("/")).map_err(|error| error.to_string())?;
    let user = user::find(&tree, &asked.user);
    let language = user::language(&tree);
    let path = entries(&tree, &data_folders(&user.home))
        .remove(&asked.app)
        .ok_or_else(|| format!("{} is not installed", asked.app))?;
    let text = tree
        .text(&path, MAX_ENTRY)
        .ok_or_else(|| format!("{path} cannot be read"))?;
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let targets: Vec<Target> = asked
        .files
        .iter()
        .map(|file| {
            Target::parse(&here(file, &mounts))
                .ok_or_else(|| format!("{file:?} is no path and no URL"))
        })
        .collect::<Result<_, _>>()?;
    let lines = if value(&text, "Exec").is_none() && asked.action.is_empty() {
        vec![activation(&asked.app, &targets)?]
    } else {
        commands(&text, &path, &asked.action, &targets, &language)?
    };
    let folder = value(&text, "Path").filter(|path| Path::new(path).is_dir());
    for mut line in lines {
        line[0] = program(&tree, &line[0]).ok_or_else(|| format!("{} is not there", line[0]))?;
        if value(&text, "Terminal").is_some_and(|value| value == "true") {
            line = in_terminal(&tree, line)?;
        }
        start(&user, folder.as_deref().unwrap_or(&user.home), &line)?;
    }
    Ok(())
}

/// Where the host's file `file` is here: the host names the folder it is in as the kernel mounts
/// it (`share-1a2b:a/b.txt`), and `mounts` (`/proc/self/mountinfo`) says where that is. Anything
/// else stays as it is.
pub fn here(file: &str, mounts: &str) -> String {
    let place = file.split_once(':').and_then(|(name, below)| {
        let known = name == DRIVES || name.starts_with(FOLDER);
        let place = known.then(|| mounted(name, mounts)).flatten()?;
        Some(format!("{}/{below}", place.trim_end_matches('/')))
    });
    place.unwrap_or_else(|| file.to_owned())
}

/// Where the folder that the kernel mounts by `name` is.
fn mounted(name: &str, mounts: &str) -> Option<String> {
    mounts.lines().find_map(|line| {
        let (mount, source) = line.split_once(" - ")?;
        let mut source = source.split(' ');
        if source.next() != Some("hosted") || source.next() != Some(name) {
            return None;
        }
        Some(plain(mount.split(' ').nth(4)?))
    })
}

/// A path as a `mountinfo` writes it, without the octal numbers that stand for its blanks.
pub(crate) fn plain(path: &str) -> String {
    let blanks = [
        ("\\040", " "),
        ("\\011", "\t"),
        ("\\012", "\n"),
        ("\\134", "\\"),
    ];
    blanks
        .iter()
        .fold(path.to_owned(), |text, (from, to)| text.replace(from, to))
}

/// The command that has D-Bus start an app that is only started so.
fn activation(id: &str, targets: &[Target]) -> Result<Vec<String>, String> {
    let name = id.strip_suffix(".desktop").unwrap_or(id);
    let object = format!("/{}", name.replace('.', "/").replace('-', "_"));
    let mut line: Vec<String> = ["busctl", "--user", "call", name, &object]
        .map(str::to_owned)
        .to_vec();
    line.push("org.freedesktop.Application".into());
    if targets.is_empty() {
        line.extend(["Activate", "a{sv}", "0"].map(str::to_owned));
    } else {
        line.extend(["Open", "asa{sv}"].map(str::to_owned));
        line.push(targets.len().to_string());
        line.extend(targets.iter().map(Target::url));
        line.push("0".into());
    }
    Ok(line)
}

fn in_terminal(tree: &dyn Tree, line: Vec<String>) -> Result<Vec<String>, String> {
    let (terminal, before) = TERMINALS
        .iter()
        .find_map(|(name, before)| Some((program(tree, name)?, before)))
        .ok_or("it runs in a terminal, and the distribution has none installed")?;
    let mut all = vec![terminal];
    all.extend(before.iter().map(|word| (*word).to_owned()));
    all.extend(line);
    Ok(all)
}

/// Starts `line` as `user`, in a session of the user's: the user's own systemd and D-Bus run
/// from then on, as they do after a login.
fn start(user: &User, folder: &str, line: &[String]) -> Result<(), String> {
    let output = Command::new("systemd-run")
        .args(["--quiet", "--collect", "--property=PAMName=login"])
        .args(["--property=Type=exec", "--property=KillMode=process"])
        .arg(format!("--uid={}", user.uid))
        .arg(format!("--working-directory={folder}"))
        .args(["--", PROGRAM, "start"])
        .args(line)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("systemd-run: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
}

/// Becomes the program of `line`, with what the user's session says its programs get (where the
/// windows go, the input method): the session's systemd keeps those values.
pub fn session(line: &[std::ffi::OsString]) -> Result<(), String> {
    let (name, arguments) = line.split_first().ok_or("there is no program to start")?;
    let mut command = Command::new(name);
    command.args(arguments);
    let said = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stderr(Stdio::null())
        .output();
    match said {
        Ok(said) if said.status.success() => {
            command.envs(environment(&String::from_utf8_lossy(&said.stdout)));
        }
        _ => eprintln!("dsl-integration: the session does not say its programs' environment"),
    }
    Err(format!("{}: {}", name.to_string_lossy(), command.exec()))
}

/// The names and values of `systemctl show-environment`: one on each line, a value that a shell
/// would read otherwise as `$'...'`.
fn environment(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (name, value) = line.split_once('=')?;
            let quoted = value.strip_prefix("$'").and_then(|v| v.strip_suffix('\''));
            Some((name.to_owned(), quoted.map_or(value.to_owned(), unquote)))
        })
        .collect()
}

fn unquote(value: &str) -> String {
    let mut bytes = Vec::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => bytes.push(b'\n'),
            Some('t') => bytes.push(b'\t'),
            Some('r') => bytes.push(b'\r'),
            Some('x') => {
                let digits: String = chars.by_ref().take(2).collect();
                bytes.extend(u8::from_str_radix(&digits, 16));
            }
            Some(other) => bytes.extend_from_slice(other.encode_utf8(&mut [0; 4]).as_bytes()),
            None => {}
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Serves the distribution's files to the host as its default user `user`, so its kernel says
/// what the host's user may do. Ends when nothing of them is open on the host.
fn files(distribution: &str, user: &str) -> Result<(), String> {
    let link = host_link::link(&format!("{FILES_LINK}{distribution}"))
        .map_err(|error| format!("the host cannot be reached: {error}"))?
        .ok_or("the host shows no files of this distribution")?;
    let tree = Root::open(Path::new("/")).map_err(|error| error.to_string())?;
    let user = user::find(&tree, user);
    become_user(&user).map_err(|error| format!("becoming {}: {error}", user.name))?;
    let places = Places {
        root: "/".into(),
        instead: Vec::new(),
    };
    serve(host_link::LinkSocket::from(link), places).map_err(|error| error.to_string())
}

fn become_user(user: &User) -> io::Result<()> {
    let name = std::ffi::CString::new(user.name.as_str())?;
    // SAFETY: a NUL-terminated name; this program has one thread here.
    let done = unsafe {
        libc::initgroups(name.as_ptr(), user.gid as _) == 0
            && libc::setgid(user.gid) == 0
            && libc::setuid(user.uid) == 0
    };
    if done {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::Files;

    #[test]
    fn lfr5_the_sessions_environment_is_read_as_systemctl_writes_it() {
        assert_eq!(
            environment("WAYLAND_DISPLAY=wayland-0\nNAME=$'two words\\t\\xed\\x95\\x9c'\nodd\n"),
            [
                ("WAYLAND_DISPLAY".to_owned(), "wayland-0".to_owned()),
                ("NAME".to_owned(), "two words\t한".to_owned())
            ]
        );
    }

    #[test]
    fn lfr5_a_file_of_the_hosts_is_opened_where_the_distribution_has_it() {
        let mounts = "36 25 0:31 / /home/me/My\\040work rw,nosuid - hosted share-1 rw\n\
                      37 25 0:32 / /mnt rw,nosuid shared:1 - hosted drives rw\n";
        assert_eq!(
            here("share-1:a/b c.txt", mounts),
            "/home/me/My work/a/b c.txt"
        );
        assert_eq!(here("drives:c/x", mounts), "/mnt/c/x");
        assert_eq!(here("mailto:a", mounts), "mailto:a");
    }

    #[test]
    fn lfr5_an_app_that_dbus_starts_is_given_its_files() {
        let line = activation("org.x.Text-Editor.desktop", &[Target::File("/a b".into())]);
        assert_eq!(
            line.unwrap()[3..],
            [
                "org.x.Text-Editor",
                "/org/x/Text_Editor",
                "org.freedesktop.Application",
                "Open",
                "asa{sv}",
                "1",
                "file:///a%20b",
                "0"
            ]
        );
    }

    #[test]
    fn lfr5_an_app_for_a_terminal_opens_in_the_one_that_is_installed() {
        let line = vec!["/usr/bin/top".to_owned()];
        assert!(in_terminal(&Files::default(), line.clone()).is_err());
        let files = Files::default().with("/usr/bin/konsole", "");
        assert_eq!(
            in_terminal(&files, line).unwrap(),
            ["/usr/bin/konsole", "-e", "/usr/bin/top"]
        );
    }
}
