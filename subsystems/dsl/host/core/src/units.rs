//! What DSL puts under `/run` of each distribution before systemd starts there, so systemd
//! brings up only what an app needs and the distribution's own files stay as its publisher made
//! them.
//!
//! systemd reads `/run/systemd/system` before `/lib/systemd/system`, and a unit linked to
//! `/dev/null` there is masked. `/run` is a fresh tmpfs at every start, so nothing of this is
//! ever written into the distribution. A user's own choice in `/etc` still wins over it.
//!
//! There is no kernel boot to wait for. systemd starts `dsl-apps.target` instead of the
//! distribution's default target: D-Bus and the journal, and nothing else until something asks
//! (logind, too, starts when D-Bus calls for it). What stays running while no app window is open
//! is systemd, journald (its log in memory, of a bounded size) and D-Bus; user services start
//! when D-Bus or a socket calls for them and stop when nobody uses them. A desktop shell, file
//! indexers, calendar and contact servers and display settings daemons are not started, because
//! the host does that work. Jobs that a distribution runs on timers start while nobody uses the
//! host ([`HOST_IDLE_JOBS`]), not on timers of their own.
//!
//! What the user turned on, by hand or by installing its package, starts as soon as all of that is
//! up, and nothing waits for it ([`services`]). What the distribution's image has turned on is off
//! until the user turns it on: the guest's first program tells the two apart and hides the
//! image's (`guest/init/src/services.linux.rs`). A mask below is for what may not run even then, or
//! what something else than its being turned on would start.
//!
//! The other parts of DSL (its windows, its joins with the host, CUDA) add their own units and
//! files the same way, as [`Addition`]s: a unit goes under `/run` and is started with the
//! target, and a file elsewhere is in a layer in memory between the publisher's files and what
//! the user changed ([`Entry::Overlaid`]), so the distribution's own files keep the publisher's
//! bytes and hashes.
//!
//! This file is included by the guest's first program too, so the host and the guest agree on
//! it.

/// One thing DSL puts into a running distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A file under `/run` with this text.
    File { path: String, text: String },
    /// A unit masked: a link to `/dev/null`.
    Mask { path: String },
    /// A symbolic link to `target`.
    Link { path: String, target: String },
    /// A file outside `/run`, which the guest shows in place of the publisher's of that name, from
    /// a layer in memory: nothing is written to any disk. A file the user put there themselves is
    /// shown before it. `mode` is the file's permission bits.
    Overlaid {
        path: String,
        text: Vec<u8>,
        mode: u32,
    },
    /// A symbolic link to `target` outside `/run`, in that layer too.
    OverlaidLink { path: String, target: String },
    /// Nothing, where the publisher has a file: that layer says that there is none.
    Hidden { path: String },
}

/// Whom a unit is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The system's systemd.
    System,
    /// Every user's own systemd.
    User,
}

/// A unit or a file a part of DSL adds to every distribution it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Addition {
    /// A unit. `started` says whether it starts with what an app needs ([`TARGET`] for the
    /// system, `default.target` for a user); otherwise it starts when a socket, D-Bus or another
    /// unit asks for it.
    Unit {
        scope: Scope,
        name: String,
        text: String,
        started: bool,
    },
    /// A file at an absolute path of the distribution.
    File {
        path: String,
        bytes: Vec<u8>,
        mode: u32,
    },
    /// A symbolic link to `target` at an absolute path of the distribution, such as a library a
    /// part has in its own folder or the host has.
    Link { path: String, target: String },
}

impl Addition {
    /// Puts the addition into `entries`.
    pub fn place(&self, entries: &mut Vec<Entry>) {
        match self {
            Addition::Unit {
                scope,
                name,
                text,
                started,
            } => {
                let (folder, target) = match scope {
                    Scope::System => ("/run/systemd/system", TARGET),
                    Scope::User => ("/run/systemd/user", "default.target"),
                };
                entries.push(Entry::File {
                    path: format!("{folder}/{name}"),
                    text: text.clone(),
                });
                if *started {
                    entries.push(Entry::Link {
                        path: format!("{folder}/{target}.wants/{name}"),
                        target: format!("{folder}/{name}"),
                    });
                }
            }
            Addition::File { path, bytes, mode } => {
                let text = std::str::from_utf8(bytes).ok().filter(|_| *mode == 0o644);
                if let (true, Some(text)) = (path.starts_with("/run/"), text) {
                    entries.push(Entry::File {
                        path: path.clone(),
                        text: text.to_owned(),
                    });
                } else {
                    entries.push(Entry::Overlaid {
                        path: path.clone(),
                        text: bytes.clone(),
                        mode: *mode,
                    });
                }
            }
            Addition::Link { path, target } => {
                let (path, target) = (path.clone(), target.clone());
                entries.push(if path.starts_with("/run/") {
                    Entry::Link { path, target }
                } else {
                    Entry::OverlaidLink { path, target }
                });
            }
        }
    }
}

/// The target systemd is told to start.
pub const TARGET: &str = "dsl-apps.target";

/// What an app needs, and all that is started for it.
const TARGET_UNIT: &str = "\
[Unit]
Description=What an app of DSL needs
Documentation=https://github.com/thisisthepy/desktop-subsystem-for-everything
Requires=sysinit.target dbus.socket systemd-journald.socket
Wants=systemd-user-sessions.service
After=sysinit.target dbus.socket systemd-journald.socket
AllowIsolate=yes
";

/// The journal is kept in memory, with a bound, and never on the disk.
const JOURNALD: &str = "\
[Journal]
Storage=volatile
RuntimeMaxUse=16M
RuntimeMaxFileSize=4M
";

/// The table of file systems a distribution starts with. The publisher's names the disks of the
/// computer its image is made for: a root by its label, and often `/boot`. None of them is here:
/// DSL puts the root together before systemd starts, of layers in the kernel's overlay file
/// system, which refuses any option of a remount, and systemd would remount it with those the
/// table gives. What a user writes into the file wins, as in any other.
const FSTAB: &str = "\
# DSL mounts this distribution's own disks before it starts, so none is named here.
# Add other file systems below, as on any computer.
";

/// System units that are masked: what the host already does, what has nothing to do in DSL (a
/// virtual network card, disks to discover, consoles), and what runs a cloud image's first
/// start.
pub const MASKED_SYSTEM: &[&str] = &[
    // A cloud image's first start and its agents.
    "cloud-init-local.service",
    "cloud-init-main.service",
    "cloud-init-network.service",
    "cloud-init.service",
    "cloud-config.service",
    "cloud-final.service",
    "cloud-init.target",
    "snapd.seeded.service",
    // It asks on the console, where nobody answers.
    "systemd-firstboot.service",
    // The network is the host's sockets: no card to configure, no resolver of its own, and the
    // clock is the host's.
    "systemd-networkd.service",
    "systemd-networkd.socket",
    "systemd-networkd-wait-online.service",
    "systemd-resolved.service",
    "systemd-timesyncd.service",
    "NetworkManager.service",
    "NetworkManager-wait-online.service",
    "ModemManager.service",
    "wpa_supplicant.service",
    // Disks, multipath and storage daemons: the host keeps the disks.
    "multipathd.service",
    "multipathd.socket",
    "udisks2.service",
    "lvm2-monitor.service",
    "iscsid.service",
    "iscsid.socket",
    "open-iscsi.service",
    "smartmontools.service",
    // It builds the files a computer shuts down from. systemd uses them only outside a container.
    "finalrd.service",
    // Consoles nobody types on: `dsl shell` opens its own terminal.
    "getty@tty1.service",
    "serial-getty@ttyS0.service",
    "console-setup.service",
    "keyboard-setup.service",
    "setvtrgb.service",
    // A desktop's own session and screen: the host is the desktop.
    "gdm.service",
    "gdm3.service",
    "lightdm.service",
    "display-manager.service",
    "plymouth-start.service",
    "plymouth-quit.service",
    "plymouth-quit-wait.service",
    "accounts-daemon.service",
    "colord.service",
    "power-profiles-daemon.service",
    "upower.service",
    "thermald.service",
    "bluetooth.service",
    "apport.service",
];

/// User units that are masked: the desktop shell, indexers, calendar and contacts, and the
/// display settings daemons.
pub const MASKED_USER: &[&str] = &[
    "tracker-miner-fs-3.service",
    "tracker-extract-3.service",
    "tracker-miner-rss-3.service",
    "localsearch-3.service",
    "localsearch-control-3.service",
    "evolution-source-registry.service",
    "evolution-calendar-factory.service",
    "evolution-addressbook-factory.service",
    "org.gnome.Shell@wayland.service",
    "org.gnome.Shell@x11.service",
    "gnome-shell-wayland.target",
    "org.gnome.SettingsDaemon.Color.service",
    "org.gnome.SettingsDaemon.Power.service",
    "org.gnome.SettingsDaemon.Housekeeping.service",
    "org.gnome.SettingsDaemon.ScreensaverProxy.service",
    "org.gnome.SettingsDaemon.Wacom.service",
    "org.gnome.SettingsDaemon.Smartcard.service",
    "org.gnome.SettingsDaemon.PrintNotifications.service",
    "org.gnome.SettingsDaemon.Rfkill.service",
    "org.gnome.SettingsDaemon.Sharing.service",
    "org.gnome.SettingsDaemon.UsbProtection.service",
    "org.gnome.Evolution-alarm-notify.service",
    "gnome-software-service.service",
    "zorin-connect.service",
];

/// A job a distribution runs on a timer of its own, which runs while the host is idle instead, so
/// the guest does not wake the computer for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Job {
    /// The name its timer and its service share.
    pub name: &'static str,
    /// How often it runs, in days, as its timer has it. One that runs several times a day runs
    /// once.
    pub days: u32,
}

const fn every(days: u32, name: &'static str) -> Job {
    Job { name, days }
}

pub const HOST_IDLE_JOBS: &[Job] = &[
    every(1, "apt-daily"),
    every(1, "apt-daily-upgrade"),
    every(1, "man-db"),
    every(1, "motd-news"),
    every(1, "logrotate"),
    every(1, "dpkg-db-backup"),
    every(1, "fwupd-refresh"),
    every(1, "update-notifier-download"),
    every(1, "snapd.snap-repair"),
    every(7, "fstrim"),
    every(7, "e2scrub_all"),
];

/// The folder of the jobs that are to start now, each an empty file with its service's name.
pub const JOBS: &str = "/run/dsl/jobs";

/// Starts the jobs in [`JOBS`]. systemd is told by the kernel when a file comes there.
const JOBS_PATH: &str = "\
[Unit]
Description=Jobs for while the host is idle
[Path]
DirectoryNotEmpty=/run/dsl/jobs
";

const JOBS_SERVICE: &str = "\
[Unit]
Description=Starts the jobs for while the host is idle
StartLimitIntervalSec=0
[Service]
Type=oneshot
WorkingDirectory=/run/dsl/jobs
ExecStart=/bin/sh -c 'set -- *; rm -f -- \"$$@\"; exec systemctl --no-block start -- \"$$@\"'
";

fn jobs() -> [Addition; 2] {
    [("path", JOBS_PATH, true), ("service", JOBS_SERVICE, false)].map(|(kind, text, started)| {
        Addition::Unit {
            scope: Scope::System,
            name: format!("dsl-jobs.{kind}"),
            text: text.to_owned(),
            started,
        }
    })
}

/// The file that is there once a distribution is up.
pub const UP: &str = "/run/dsl/up";

/// Starts what the user turned on. systemd is told by the kernel when [`UP`] comes there. What
/// systemd starts with has ended by then, so a service that takes long, or never comes up, holds
/// up nothing.
const SERVICES_PATH: &str = "\
[Unit]
Description=Waits until the distribution is up
[Path]
PathExists=/run/dsl/up
Unit=dsl-services.target
";

/// The units that start `turned_on`, the names of the units the user turned on. They are named in
/// a unit's text and not by links, which `systemctl` would take for the user's own.
pub fn services<'a>(turned_on: impl IntoIterator<Item = &'a str>) -> Vec<Addition> {
    let wants: String = turned_on
        .into_iter()
        .map(|name| format!("Wants={name}\n"))
        .collect();
    if wants.is_empty() {
        return Vec::new();
    }
    let target = format!("[Unit]\nDescription=What the user turned on\n{wants}");
    [
        ("dsl-services.path", SERVICES_PATH.to_owned(), true),
        ("dsl-services.target", target, false),
    ]
    .map(|(name, text, started)| Addition::Unit {
        scope: Scope::System,
        name: name.to_owned(),
        text,
        started,
    })
    .into()
}

/// The keys of the distribution's SSH server. An image has none, and the program that makes them
/// at the first start of a rented computer does not run here.
const SSH_KEYS: &str = "\
[Unit]
Description=Makes the keys of the SSH server
ConditionPathExistsGlob=!/etc/ssh/ssh_host_*_key
[Service]
Type=oneshot
ExecStart=/usr/bin/ssh-keygen -A
";

const SSH_NEEDS_KEYS: &str = "\
[Unit]
Wants=dsl-ssh-keys.service
After=dsl-ssh-keys.service
";

/// Everything under `/run` for one distribution. `nameservers` are the host's DNS servers,
/// which the distribution's `/etc/resolv.conf` reaches through systemd-resolved's own path,
/// so it needs no resolver running.
pub fn entries(nameservers: &[String], additions: &[Addition]) -> Vec<Entry> {
    let mut entries = vec![
        Entry::File {
            path: format!("/run/systemd/system/{TARGET}"),
            text: TARGET_UNIT.to_owned(),
        },
        Entry::File {
            path: "/run/systemd/journald.conf.d/dsl.conf".to_owned(),
            text: JOURNALD.to_owned(),
        },
        Entry::Overlaid {
            path: "/etc/fstab".to_owned(),
            text: FSTAB.into(),
            mode: 0o644,
        },
        Entry::File {
            path: "/run/systemd/system/dsl-ssh-keys.service".to_owned(),
            text: SSH_KEYS.to_owned(),
        },
        Entry::File {
            path: "/run/systemd/system/ssh.service.d/dsl.conf".to_owned(),
            text: SSH_NEEDS_KEYS.to_owned(),
        },
    ];
    for unit in MASKED_SYSTEM {
        entries.push(Entry::Mask {
            path: format!("/run/systemd/system/{unit}"),
        });
    }
    for job in HOST_IDLE_JOBS {
        entries.push(Entry::Mask {
            path: format!("/run/systemd/system/{}.timer", job.name),
        });
    }
    for unit in MASKED_USER {
        entries.push(Entry::Mask {
            path: format!("/run/systemd/user/{unit}"),
        });
    }
    let resolv: String = nameservers
        .iter()
        .map(|server| format!("nameserver {server}\n"))
        .collect();
    for path in [
        "/run/systemd/resolve/stub-resolv.conf",
        "/run/systemd/resolve/resolv.conf",
    ] {
        entries.push(Entry::File {
            path: path.to_owned(),
            text: format!("# The host's DNS servers, which DSL writes at each start.\n{resolv}"),
        });
    }
    for addition in jobs().iter().chain(additions) {
        addition.place(&mut entries);
    }
    entries
}

/// The arguments systemd starts with in a distribution: it is the namespace's first process and
/// starts [`TARGET`] alone. `shown` has it say on the console what it starts.
///
/// At what it takes for the first start of a computer systemd turns on every unit that the
/// distribution would have on, which would then pass for the user's. DSL's is none: the image was
/// installed already.
pub fn systemd_arguments(shown: bool) -> Vec<String> {
    vec![
        "/sbin/init".to_owned(),
        format!("--unit={TARGET}"),
        "--system".to_owned(),
        "--log-target=journal-or-kmsg".to_owned(),
        format!("--show-status={shown}"),
        "systemd.condition-first-boot=no".to_owned(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(entries: &[Entry]) -> Vec<&str> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Mask { path } => Some(path.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn l_fr3_systemd_starts_only_the_apps_target() {
        let arguments = systemd_arguments(false);
        assert_eq!(arguments[0], "/sbin/init");
        assert!(arguments.contains(&format!("--unit={TARGET}")));
        let entries = entries(&[], &[]);
        let Entry::File { text, .. } = &entries[0] else {
            panic!()
        };
        // Nothing the target pulls in is a desktop, a network card or a timer.
        assert!(!text.contains("graphical.target") && !text.contains("network-online"));
        assert!(!text.contains("timers.target"));
        // The one that keeps logins starts when D-Bus is asked for it.
        assert!(!text.contains("logind"));
    }

    #[test]
    fn l_nfr1_everything_but_the_table_of_file_systems_is_under_run() {
        for entry in entries(&["192.0.2.1".into()], &[]) {
            let path = match &entry {
                Entry::File { path, .. } | Entry::Mask { path } | Entry::Link { path, .. } => path,
                Entry::Overlaid { path, .. } => {
                    assert_eq!(path, "/etc/fstab", "a file of the publisher's is hidden");
                    continue;
                }
                Entry::OverlaidLink { path, .. } | Entry::Hidden { path } => {
                    panic!("{path} is not DSL's own")
                }
            };
            assert!(path.starts_with("/run/"), "{path}");
        }
    }

    #[test]
    fn l_fr3_the_table_of_file_systems_names_no_disk_the_distribution_does_not_have() {
        let entries = entries(&[], &[]);
        let table = entries.iter().find_map(|entry| match entry {
            Entry::Overlaid { path, text, .. } if path == "/etc/fstab" => Some(text),
            _ => None,
        });
        let table = std::str::from_utf8(table.unwrap()).unwrap();
        // systemd-remount-fs remounts `/` with the options of its line when there is one.
        assert!(table.ends_with('\n'));
        assert!(table.lines().all(|line| line.starts_with('#')), "{table}");
    }

    #[test]
    fn l_nfr1_desktop_shell_indexers_and_timers_do_not_start() {
        let entries = entries(&[], &[]);
        let masked = masked(&entries);
        for name in [
            "tracker-miner-fs-3.service",
            "evolution-calendar-factory.service",
            "org.gnome.Shell@wayland.service",
            "apt-daily.timer",
            "man-db.timer",
            "fstrim.timer",
        ] {
            assert!(masked.iter().any(|path| path.ends_with(name)), "{name}");
        }
        // D-Bus and the journal are never masked.
        assert!(!masked
            .iter()
            .any(|path| path.contains("dbus") || path.contains("journald")));
    }

    #[test]
    fn l_nfr1_the_jobs_wait_for_the_host_without_a_process() {
        assert!(JOBS_PATH.contains(&format!("DirectoryNotEmpty={JOBS}\n")));
        assert!(JOBS_SERVICE.contains(&format!("WorkingDirectory={JOBS}\n")));
        let entries = entries(&[], &[]);
        let wanted = |name: &str| {
            let link = format!("/run/systemd/system/{TARGET}.wants/{name}");
            let mut entries = entries.iter();
            entries.any(|entry| matches!(entry, Entry::Link { path, .. } if *path == link))
        };
        assert!(wanted("dsl-jobs.path") && !wanted("dsl-jobs.service"));
    }

    #[test]
    fn l_fr3_the_user_can_turn_on_the_images_servers() {
        let entries = entries(&[], &[]);
        let masked = masked(&entries);
        // `systemctl enable` refuses a unit that is masked.
        for name in ["ssh.service", "ssh.socket", "unattended-upgrades.service"] {
            assert!(!masked.iter().any(|path| path.ends_with(name)), "{name}");
        }
    }

    #[test]
    fn l_fr3_what_the_user_turned_on_starts_once_the_distribution_is_up() {
        assert!(services([]).is_empty());
        let units = services(["atd.service", "mine@a.timer"]);
        let unit = |wanted: &str| {
            units.iter().find_map(|unit| match unit {
                Addition::Unit {
                    name,
                    text,
                    started,
                    ..
                } if name == wanted => Some((text.as_str(), *started)),
                _ => None,
            })
        };
        let (target, started) = unit("dsl-services.target").unwrap();
        assert!(target.ends_with("Wants=atd.service\nWants=mine@a.timer\n"));
        assert!(!started, "the distribution would not be up before them");
        let (path, started) = unit("dsl-services.path").unwrap();
        assert!(path.contains(&format!("PathExists={UP}\n")) && started);
    }

    #[test]
    fn l_fr3_no_start_is_a_computers_first() {
        let word = "systemd.condition-first-boot=no";
        assert!(systemd_arguments(false).iter().any(|it| it == word));
    }

    #[test]
    fn the_journal_stays_in_memory_with_a_bound() {
        assert!(JOURNALD.contains("Storage=volatile") && JOURNALD.contains("RuntimeMaxUse="));
    }

    #[test]
    fn l_fr2_an_added_unit_starts_with_the_target_and_lives_under_run() {
        let unit = Addition::Unit {
            scope: Scope::System,
            name: "dsl-example.service".into(),
            text: "[Service]\nExecStart=/bin/true\n".into(),
            started: true,
        };
        let entries = entries(&[], &[unit]);
        assert!(entries.contains(&Entry::Link {
            path: format!("/run/systemd/system/{TARGET}.wants/dsl-example.service"),
            target: "/run/systemd/system/dsl-example.service".into(),
        }));
    }

    #[test]
    fn lfr8_an_added_link_outside_run_is_overlaid_not_written() {
        let link = Addition::Link {
            path: "/usr/lib/x86_64-linux-gnu/libcuda.so.1".into(),
            target: "/run/dsl/parts/cuda/libcuda.so.1".into(),
        };
        assert!(matches!(
            entries(&[], &[link]).last(),
            Some(Entry::OverlaidLink { path, .. }) if path.ends_with("libcuda.so.1")
        ));
    }

    #[test]
    fn l_fr2_an_added_file_outside_run_is_overlaid_not_written() {
        let file = Addition::File {
            path: "/usr/lib/x86_64-linux-gnu/libexample.so.1".into(),
            bytes: vec![0x7f, b'E', b'L', b'F'],
            mode: 0o755,
        };
        let entries = entries(&[], &[file]);
        assert!(matches!(
            entries.last(),
            Some(Entry::Overlaid { path, mode: 0o755, .. }) if path.ends_with("libexample.so.1")
        ));
    }
}
