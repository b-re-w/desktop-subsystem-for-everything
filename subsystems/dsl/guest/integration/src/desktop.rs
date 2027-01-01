//! The desktops that are added to a distribution and come with files of their own, which may be made for
//! another release of it. Such a desktop is no second system: it is a tree of files in the one that runs.
//! The distribution's own systemd starts each of its apps with that tree as its root ([`RootDirectory=`]),
//! so there is one set of users, of processes and of packages, and one system bus.
//!
//! What a program finds in the tree:
//!
//! - the homes, `/tmp`, `/run`, `/dev` and the host's folders are the distribution's ([`SHARED`]);
//! - `/etc` and `/usr` are the desktop's own, but for who the users are and what the computer is called
//!   ([`FROM_THE_SYSTEM`]);
//! - a program that is not there is the distribution's: by its name at the end of the `PATH` ([`BIN`]), in the
//!   list of apps, and as the shell that a terminal opens. Each of these asks the user's systemd for it
//!   (`outside`), which runs in the distribution, so that it has the distribution's files. What is installed
//!   from such a shell is thus installed in the distribution.
//!
//! A program of both is the desktop's in the desktop. The desktop has a bus of its own for each user and its
//! own settings database, since two releases of one program would answer for each other otherwise.
//!
//! [`RootDirectory=`]: https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html

use std::collections::{BTreeMap, BTreeSet};

use dsx_base::desktop_entry::value;

use crate::apps::{data_folders, entries, MAX_ENTRY};
use crate::session;
use crate::tree::{Kind, Tree};
use crate::units::PROGRAM;

/// Where the trees are, each by the name of its desktop.
pub const TREES: &str = "/run/dsl/desktops";

/// What the desktops have of the distribution's programs. The name of a file in it says what it runs.
pub const PROGRAMS: &str = "/run/dsl/programs";

/// The programs by their names, for the end of a `PATH`.
pub const BIN: &str = "/run/dsl/programs/bin";

/// The shell of every user in a desktop.
pub const SHELL: &str = "/run/dsl/programs/shell";

/// Where a desktop has the distribution's `/etc` and `/usr`.
pub const SYSTEM: &str = "/run/dsl/system";

/// Folders that are the distribution's in a desktop too, as far as it has them, with all that is mounted there.
pub const SHARED: [&str; 13] = [
    "/home",
    "/root",
    "/tmp",
    "/var/tmp",
    "/srv",
    "/media",
    "/mnt",
    "/dev",
    "/proc",
    "/sys",
    // What the software app installs besides packages.
    "/var/lib/flatpak",
    "/var/lib/snapd",
    "/snap",
];

/// Files of `/etc` that a desktop has from the distribution, by links that hold when the file is replaced.
pub const FROM_THE_SYSTEM: [&str; 9] = [
    "group",
    "shadow",
    "hosts",
    "hostname",
    "resolv.conf",
    "timezone",
    "machine-id",
    "locale.conf",
    "default/locale",
];

/// The variable that says to a program which desktop it runs in.
pub const VARIABLE: &str = "DSL_DESKTOP";

/// What the variable of the desktop's own names is called.
pub const NAMES: &str = "XDG_CURRENT_DESKTOP";

/// The desktop's part of the name of a system (`ubuntu-26.04+zorin-18-core`), which its tree is called by.
pub fn name_of(id: &str) -> &str {
    id.split_once('+').map_or(id, |(_, name)| name)
}

/// Where the tree of `name` is in the distribution.
pub fn tree(name: &str) -> String {
    format!("{TREES}/{name}")
}

/// Where the bus of the user `uid` in the desktop `name` is.
pub fn bus(name: &str, uid: u32) -> String {
    format!("{}/bus-{name}", session::folder(uid))
}

/// The units of that bus, by name: systemd listens, and the first program that connects starts it. It starts what
/// is asked for by name from the desktop's files, as it runs there itself.
pub fn units(name: &str, uid: u32, names: &str) -> [(String, String); 2] {
    let unit = format!("dsl-desktop-{name}-bus-{uid}");
    [
        (
            format!("{unit}.socket"),
            format!(
                "\
[Unit]
Description=Waits for the first app of user {uid} in {name}
[Socket]
ListenStream={}
SocketUser={uid}
SocketMode=0600
",
                bus(name, uid)
            ),
        ),
        (
            format!("{unit}.service"),
            format!(
                "\
[Unit]
Description=The bus of user {uid} in {name}
StartLimitIntervalSec=0
[Service]
Type=notify
NotifyAccess=all
ExecStart={PROGRAM} start /usr/bin/dbus-daemon --session --address=systemd: --nofork --nopidfile
User={uid}
PAMName=login
RootDirectory={}
Environment={VARIABLE}={name} XDG_SESSION_CLASS=background
Environment=\"{NAMES}={names}\"
",
                tree(name)
            ),
        ),
    ]
}

/// What a program of the desktop `name` finds otherwise than one of the distribution's, for the user `uid`.
/// `names` is what the desktop calls itself, and `path` the `PATH` it would have.
pub fn variables(name: &str, uid: u32, names: &str, path: &str) -> [(&'static str, String); 5] {
    [
        (VARIABLE, name.to_owned()),
        (NAMES, names.to_owned()),
        (
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", bus(name, uid)),
        ),
        // The desktop's own apps first, then the distribution's.
        (
            "XDG_DATA_DIRS",
            format!("/usr/local/share:/usr/share:{PROGRAMS}"),
        ),
        ("PATH", format!("{}:{BIN}", without_ours(path))),
    ]
}

/// `path` without the folder that leads to the distribution's programs.
fn without_ours(path: &str) -> String {
    let others: Vec<&str> = path.split(':').filter(|folder| *folder != BIN).collect();
    others.join(":")
}

/// The environment that a program of the distribution gets from one of a desktop, whose own is `all`: that of the
/// desktop alone is left out, and the bus is the distribution's. What no systemd takes as a name is left out too.
pub fn environment_outside(
    all: impl Iterator<Item = (String, String)>,
    uid: u32,
) -> BTreeMap<String, String> {
    const OF_A_DESKTOP: [&str; 3] = [VARIABLE, NAMES, "XDG_DATA_DIRS"];
    // systemd says these to its own programs itself.
    const OF_A_UNIT: [&str; 7] = [
        "NOTIFY_SOCKET",
        "INVOCATION_ID",
        "JOURNAL_STREAM",
        "SYSTEMD_EXEC_PID",
        "LISTEN_FDS",
        "LISTEN_PID",
        "LISTEN_FDNAMES",
    ];
    let is_name = |name: &str| {
        let is_letter = |byte: u8| byte == b'_' || byte.is_ascii_alphanumeric();
        !name.is_empty() && name.bytes().all(is_letter) && !name.as_bytes()[0].is_ascii_digit()
    };
    let others = [OF_A_DESKTOP.as_slice(), OF_A_UNIT.as_slice()].concat();
    let mut kept: BTreeMap<String, String> = all
        .filter(|(name, _)| is_name(name) && !others.contains(&name.as_str()))
        .collect();
    if let Some(path) = kept.get_mut("PATH") {
        *path = without_ours(path);
    }
    kept.insert(
        "DBUS_SESSION_BUS_ADDRESS".into(),
        format!("unix:path={}/bus", session::folder(uid)),
    );
    kept
}

/// The distribution's `/etc/passwd` as a desktop has it: every shell that somebody can type in is the
/// distribution's.
pub fn passwd(text: &str) -> String {
    let line = |line: &str| match line.rsplit_once(':') {
        Some((before, shell)) if !shell.ends_with("nologin") && !shell.ends_with("false") => {
            format!("{before}:{SHELL}\n")
        }
        _ => format!("{line}\n"),
    };
    text.lines().map(line).collect()
}

/// The profile of the desktop's settings database, whose own is `own`, empty without one: what the user sets there
/// goes to a database of the desktop's, and not to that of the distribution's programs.
pub fn settings_profile(own: &str, name: &str) -> String {
    let mine = format!("user-db:{name}");
    let mut is_first = true;
    let mut lines: Vec<String> = Vec::new();
    for line in own.lines() {
        if line.trim().starts_with("user-db:") && std::mem::take(&mut is_first) {
            lines.push(mine.clone());
        } else {
            lines.push(line.to_owned());
        }
    }
    if is_first {
        lines.insert(0, mine);
    }
    lines.join("\n") + "\n"
}

/// What the desktop whose files are in `tree` calls itself to its programs (`zorin:GNOME`), as its login screen would
/// say. Of several sessions the one that has the system's own name is its own.
pub fn names(tree: &dyn Tree) -> String {
    let release = tree
        .text("/usr/lib/os-release", MAX_ENTRY)
        .unwrap_or_default();
    let own = release
        .lines()
        .find_map(|line| line.strip_prefix("ID="))
        .map(|id| id.trim_matches(['"', '\'']).to_ascii_lowercase());
    let mut all: Vec<String> = Vec::new();
    for folder in ["/usr/share/wayland-sessions", "/usr/share/xsessions"] {
        for (file, kind) in tree.list(folder) {
            if kind != Kind::File || !file.ends_with(".desktop") {
                continue;
            }
            let text = tree.text(&format!("{folder}/{file}"), MAX_ENTRY);
            let said = text.and_then(|text| value(&text, "DesktopNames"));
            let said = said.map(|said| said.trim_end_matches(';').replace(';', ":"));
            let is_plain = |said: &String| {
                let is_part = |byte: u8| byte.is_ascii_alphanumeric() || b":-_.".contains(&byte);
                !said.is_empty() && said.bytes().all(is_part)
            };
            all.extend(said.filter(is_plain));
        }
    }
    all.sort();
    let is_own = |said: &&String| {
        let mut parts = said.split(':').map(str::to_ascii_lowercase);
        parts.any(|part| Some(&part) == own.as_ref())
    };
    let found = all.iter().find(is_own).or(all.first());
    found.cloned().unwrap_or_else(|| "GNOME".to_owned())
}

/// The distribution's programs, as its desktops have them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outside {
    /// The `.desktop` files by their names, each of which runs the app in the distribution, and the list of which
    /// opens what.
    pub apps: BTreeMap<String, String>,
    /// The names of the programs.
    pub programs: BTreeSet<String>,
}

/// The name of the list of the kinds of files that the apps of a folder open.
const KINDS: &str = "mimeinfo.cache";

impl Outside {
    /// Looks for them in the distribution whose files are in `tree`. What is only in a user's home is not
    /// among them: a desktop has the same homes.
    pub fn find(tree: &dyn Tree) -> Outside {
        let data: Vec<String> = data_folders("").into_iter().skip(2).collect();
        let mut found = Outside::default();
        let mut kinds: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (id, path) in entries(tree, &data) {
            let Some(text) = tree.text(&path, MAX_ENTRY) else {
                continue;
            };
            let Some(entry) = entry(&text) else {
                continue;
            };
            for kind in value(&text, "MimeType").unwrap_or_default().split(';') {
                let apps = kinds.entry(kind.trim().to_owned()).or_default();
                if !kind.trim().is_empty() && !apps.contains(&id) {
                    apps.push(id.clone());
                }
            }
            found.apps.insert(id, entry);
        }
        kinds.remove("");
        let lines = (kinds.iter()).map(|(kind, apps)| format!("{kind}={};\n", apps.join(";")));
        let list = format!("[MIME Cache]\n{}", lines.collect::<String>());
        found.apps.insert(KINDS.to_owned(), list);
        for folder in [
            "/usr/local/bin",
            "/usr/bin",
            "/snap/bin",
            "/usr/games",
            "/usr/local/games",
        ] {
            let names = tree.list(folder).into_iter();
            let files = names.filter(|(_, kind)| *kind == Kind::File);
            found.programs.extend(files.map(|(name, _)| name));
        }
        found
    }
}

/// The `.desktop` file `text` of the distribution as a desktop has it. `None` for one that names no program. Whether
/// the program is there is not for the desktop's files to say, nor are its services known on the desktop's bus.
fn entry(text: &str) -> Option<String> {
    value(text, "Exec")?;
    let mut lines = String::new();
    for line in text.lines() {
        let key = line.split(['=', '[']).next().unwrap_or_default().trim();
        match (key, line.split_once('=')) {
            ("TryExec" | "DBusActivatable", _) => {}
            ("Exec", Some((_, command))) => {
                lines += &format!("Exec={PROGRAM} outside {}\n", command.trim_start());
            }
            _ => {
                lines += line;
                lines.push('\n');
            }
        }
    }
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::Files;

    const EDITOR: &str = "\
[Desktop Entry]
Type=Application
Name=Editor
TryExec=editor
Exec=\"/opt/my editor/run\" %U
DBusActivatable=true
MimeType=text/plain;image/png;
Actions=new;

[Desktop Action new]
Name=New
Exec=editor --new
";

    #[test]
    fn x_fr39_an_app_of_the_distribution_runs_there_from_a_desktop() {
        let tree = Files::default()
            .with("/usr/share/applications/editor.desktop", EDITOR)
            .with("/home/me/.local/share/applications/mine.desktop", EDITOR)
            .with(
                "/usr/share/applications/bus-only.desktop",
                "[Desktop Entry]\nName=Only\nDBusActivatable=true\n",
            )
            .with("/usr/bin/editor", "")
            .with("/snap/bin/player", "");
        let found = Outside::find(&tree);
        let names: Vec<&str> = found.apps.keys().map(String::as_str).collect();
        assert_eq!(names, ["editor.desktop", "mimeinfo.cache"]);
        let entry = &found.apps["editor.desktop"];
        assert!(entry.contains(&format!(
            "\nExec={PROGRAM} outside \"/opt/my editor/run\" %U\n"
        )));
        assert!(entry.contains(&format!("\nExec={PROGRAM} outside editor --new\n")));
        // The desktop would look for these among its own files.
        assert!(!entry.contains("TryExec") && !entry.contains("DBusActivatable"));
        assert!(entry.contains("\nActions=new;\n"));
        let kinds = &found.apps["mimeinfo.cache"];
        assert!(kinds.contains("\ntext/plain=editor.desktop;\n"));
        let programs: Vec<&String> = found.programs.iter().collect();
        assert_eq!(programs, ["editor", "player"]);
    }

    #[test]
    fn x_fr39_a_desktop_has_a_bus_and_settings_of_its_own() {
        let all = variables("zorin", 1000, "zorin:GNOME", "/usr/bin:/bin");
        let of = |wanted: &str| {
            let found = all.iter().find(|(name, _)| *name == wanted);
            found.map(|(_, value)| value.as_str()).unwrap()
        };
        let address = of("DBUS_SESSION_BUS_ADDRESS");
        let [(_, socket), (_, service)] = units("zorin", 1000, "zorin:GNOME");
        let place = address.strip_prefix("unix:path=").unwrap();
        assert!(socket.contains(&format!("ListenStream={place}\nSocketUser=1000\n")));
        assert!(service.contains("\nRootDirectory=/run/dsl/desktops/zorin\n"));
        assert!(service.contains("\nEnvironment=\"XDG_CURRENT_DESKTOP=zorin:GNOME\"\n"));
        // Its own programs come first.
        assert_eq!(of("PATH"), "/usr/bin:/bin:/run/dsl/programs/bin");
        assert!(of("XDG_DATA_DIRS").ends_with(":/usr/share:/run/dsl/programs"));

        assert_eq!(settings_profile("", "zorin"), "user-db:zorin\n");
        assert_eq!(
            settings_profile("user-db:user\nsystem-db:local\n", "zorin"),
            "user-db:zorin\nsystem-db:local\n"
        );
    }

    #[test]
    fn x_fr39_a_program_outside_gets_nothing_that_is_the_desktops() {
        let all = [
            ("DSL_DESKTOP", "zorin"),
            ("XDG_CURRENT_DESKTOP", "zorin:GNOME"),
            ("XDG_DATA_DIRS", "/usr/share:/run/dsl/programs"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/x"),
            ("NOTIFY_SOCKET", "/run/systemd/notify"),
            ("PATH", "/usr/bin:/run/dsl/programs/bin:/opt/bin"),
            ("LANG", "ko_KR.UTF-8"),
            ("BASH_FUNC_f%%", "() { :; }"),
        ];
        let all = all.map(|(name, value)| (name.to_owned(), value.to_owned()));
        let kept = environment_outside(all.into_iter(), 1000);
        let kept: Vec<(&str, &str)> = (kept.iter())
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        assert_eq!(
            kept,
            [
                (
                    "DBUS_SESSION_BUS_ADDRESS",
                    "unix:path=/run/dsl/users/1000/bus"
                ),
                ("LANG", "ko_KR.UTF-8"),
                ("PATH", "/usr/bin:/opt/bin"),
            ]
        );
    }

    #[test]
    fn x_fr39_the_users_of_a_desktop_are_the_distributions_with_its_shells() {
        let users = "root:x:0:0:root:/root:/bin/bash\n\
                     daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n\
                     ana:x:1000:1000::/home/ana:/usr/bin/zsh\n";
        assert_eq!(
            passwd(users),
            "root:x:0:0:root:/root:/run/dsl/programs/shell\n\
             daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n\
             ana:x:1000:1000::/home/ana:/run/dsl/programs/shell\n"
        );
    }

    #[test]
    fn x_fr39_a_desktop_says_what_it_is_as_its_own_session_does() {
        let session = |names: &str| format!("[Desktop Entry]\nName=S\nDesktopNames={names}\n");
        let tree = Files::default()
            .with("/usr/lib/os-release", "NAME=\"Zorin OS\"\nID=zorin\n")
            .with(
                "/usr/share/wayland-sessions/gnome.desktop",
                session("GNOME"),
            )
            .with(
                "/usr/share/wayland-sessions/zorin.desktop",
                session("zorin;GNOME;"),
            );
        assert_eq!(names(&tree), "zorin:GNOME");
        assert_eq!(names(&Files::default()), "GNOME");
        // It goes into a unit, so nothing else than names is taken.
        let odd = Files::default().with("/usr/share/xsessions/a.desktop", session("a\" b"));
        assert_eq!(names(&odd), "GNOME");
    }

    #[test]
    fn x_fr39_a_desktop_is_called_by_its_own_part_of_the_name() {
        assert_eq!(name_of("ubuntu-26.04+zorin-18-core"), "zorin-18-core");
        assert_eq!(tree("zorin-18-core"), "/run/dsl/desktops/zorin-18-core");
    }
}
