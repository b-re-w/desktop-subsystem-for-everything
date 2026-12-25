//! Which services the user turned on, as opposed to those the distribution's image came with.
//!
//! A unit is turned on by a link to it in the folder of what a target starts
//! (`multi-user.target.wants`), whether `systemctl enable` makes the link or a package that is
//! installed. The image's links are on the publisher's disk, which nobody writes, and all that was
//! made since is on the user's disk. So the disk a link is on says whose it is, and nothing has to
//! be recorded.
//!
//! The image's links to what a computer starts are hidden from the distribution. What they name is
//! off in DSL, `systemctl` says so, and one that the user turns on gets a link as any other does:
//! `systemctl enable` makes none where there is one. A package that is updated turns nothing on
//! that is off.
//!
//! systemd's own rules hold for the rest: what a service needs comes with it, a masked one does
//! not start, and one that was turned off has no link.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::path::Path;

use crate::units::Entry;

/// Where a unit can be turned on, the user's own place first.
const FOLDERS: [&str; 3] = [
    "etc/systemd/system",
    "usr/local/lib/systemd/system",
    "usr/lib/systemd/system",
];

/// The targets a computer reaches as it starts, which DSL does not start: its services would come
/// with them. What is turned on for another target or unit starts with that, by systemd.
const STARTS: [&str; 8] = [
    "default.target",
    "graphical.target",
    "multi-user.target",
    "basic.target",
    "sockets.target",
    "timers.target",
    "paths.target",
    "remote-fs.target",
];

/// The targets DSL starts too, before a distribution is up. A service the user turned on for one
/// of them would hold up everything if it did not come up, so it starts with the others.
const EARLY: [&str; 3] = ["sysinit.target", "local-fs.target", "swap.target"];

const KINDS: [&str; 2] = ["wants", "requires"];

/// Links of the image's by which D-Bus starts a service whenever a program looks for it, which
/// `systemctl enable` makes too: a server on a port, which the user has to ask for.
const CALLED: [&str; 1] = ["dbus-org.freedesktop.Avahi.service"];

/// The user's changes to a distribution, and the publisher's files.
#[derive(Clone, Copy)]
pub struct Layers<'a> {
    pub user: &'a Path,
    pub image: &'a Path,
}

impl Layers<'_> {
    /// Whether the distribution has a file at `path`.
    fn has(&self, path: &str) -> bool {
        match fs::symlink_metadata(self.user.join(path)) {
            // How the overlay file system keeps that a file was deleted.
            Ok(about) => !about.file_type().is_char_device(),
            Err(_) => fs::symlink_metadata(self.image.join(path)).is_ok(),
        }
    }
}

/// The names of the units that the user turned on.
pub fn turned_on(layers: Layers) -> BTreeSet<String> {
    let mut units = BTreeSet::new();
    for folder in FOLDERS {
        for (target, kind) in pairs(&STARTS) {
            let wanted = format!("{folder}/{target}.{kind}");
            let own = links(&layers.user.join(&wanted))
                .into_iter()
                .filter(|name| {
                    // A package of the image's that was updated writes its own files anew.
                    folder == FOLDERS[0] || !layers.image.join(&wanted).join(name).is_symlink()
                });
            units.extend(own);
        }
    }
    units.extend(early(layers.user).into_iter().map(|(_, name)| name));
    units.extend(by_scripts(layers));
    // Who keeps a user's services without a session is systemd's keeper of logins, which starts
    // those users' as it starts itself.
    let lingering = fs::read_dir(layers.user.join("var/lib/systemd/linger"));
    if lingering.is_ok_and(|mut users| {
        users.any(|user| user.is_ok_and(|user| user.file_type().is_ok_and(|kind| kind.is_file())))
    }) {
        units.insert("systemd-logind.service".to_owned());
    }
    units.retain(|name| is_unit(name));
    units
}

/// Hides what the image has turned on for a computer's start.
pub fn kept_down(image: &Path) -> Vec<Entry> {
    let folder = FOLDERS[0];
    let started = pairs(&STARTS).flat_map(|(target, kind)| {
        let wanted = format!("{folder}/{target}.{kind}");
        let names = links(&image.join(&wanted)).into_iter();
        names.map(move |name| format!("/{wanted}/{name}"))
    });
    let called = CALLED.iter().map(|name| format!("{folder}/{name}"));
    let called = called.filter(|path| image.join(path).is_symlink());
    started
        .chain(called.map(|path| format!("/{path}")))
        .map(|path| Entry::Hidden { path })
        .collect()
}

/// Has systemd leave out, of what it starts before the distribution is up, the services that the
/// user turned on. This folder comes before the user's, and an empty file in it stands for none.
pub fn moved(user: &Path) -> Vec<Entry> {
    let moved = early(user).into_iter().filter(|(_, name)| is_unit(name));
    moved
        .map(|(wanted, name)| Entry::Mask {
            path: format!("/run/systemd/system.control/{wanted}/{name}"),
        })
        .collect()
}

/// The services the user turned on for the targets of [`EARLY`], each with the folder of its link.
/// Other units stay there: a file system is mounted before anybody looks for its files.
fn early(user: &Path) -> Vec<(String, String)> {
    let wanted = pairs(&EARLY).map(|(target, kind)| format!("{target}.{kind}"));
    wanted
        .flat_map(|wanted| {
            let names = links(&user.join(FOLDERS[0]).join(&wanted)).into_iter();
            let names = names.filter(|name| name.ends_with(".service"));
            names.map(move |name| (wanted.clone(), name))
        })
        .collect()
}

/// The services that packages turned on the old way, by scripts in the folders of the run levels.
/// systemd makes a unit of a script only where there is none of its name.
fn by_scripts(layers: Layers) -> Vec<String> {
    let scripts = (2..=5).flat_map(|level| links(&layers.user.join(format!("etc/rc{level}.d"))));
    let names = scripts.filter_map(|script| {
        let name = script.strip_prefix('S')?;
        let name = name.trim_start_matches(|digit: char| digit.is_ascii_digit());
        let name = name.strip_suffix(".sh").unwrap_or(name);
        (!name.is_empty()).then(|| format!("{name}.service"))
    });
    names
        .filter(|name| {
            let mut places = FOLDERS.iter().map(|folder| format!("{folder}/{name}"));
            !places.any(|place| layers.has(&place))
        })
        .collect()
}

fn pairs<'a>(targets: &'a [&'a str]) -> impl Iterator<Item = (&'a str, &'a str)> {
    let pairs = targets
        .iter()
        .map(|target| KINDS.map(|kind| (*target, kind)));
    pairs.flatten()
}

/// The names of the links in `folder`.
fn links(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_symlink()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// Whether systemd takes `name` for a unit's: it is written into a unit's text. One that lacks the
/// instance it is of cannot start.
fn is_unit(name: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || ":-_.\\@".contains(c);
    name.len() < 256
        && name.chars().all(is_allowed)
        && !name.contains("@.")
        && name
            .rsplit_once('.')
            .is_some_and(|(name, kind)| !name.is_empty() && !kind.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    /// The two disks of a distribution, by the links on each.
    struct Disks(PathBuf);

    impl Disks {
        fn new(name: &str, image: &[&str], user: &[&str]) -> Disks {
            let base = std::env::temp_dir().join(format!("dsl-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            for (disk, paths) in [("image", image), ("user", user)] {
                fs::create_dir_all(base.join(disk)).unwrap();
                for path in paths {
                    let place = base.join(disk).join(path);
                    fs::create_dir_all(place.parent().unwrap()).unwrap();
                    // Where it leads is not in the namespace that looks.
                    symlink("/usr/lib/systemd/system/nowhere", place).unwrap();
                }
            }
            Disks(base)
        }

        fn turned_on(&self) -> Vec<String> {
            let layers = Layers {
                user: &self.0.join("user"),
                image: &self.0.join("image"),
            };
            turned_on(layers).into_iter().collect()
        }
    }

    impl Drop for Disks {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn l_fr3_only_what_was_turned_on_after_the_image_was_made_starts() {
        let disks = Disks::new(
            "turned-on",
            &[
                "etc/systemd/system/multi-user.target.wants/rsyslog.service",
                "etc/systemd/system/multi-user.target.wants/cron.service",
                "etc/systemd/system/timers.target.wants/man-db.timer",
                "usr/lib/systemd/system/multi-user.target.wants/getty.target",
            ],
            &[
                "etc/systemd/system/multi-user.target.wants/postgresql.service",
                // One of the image's, which the user turned on.
                "etc/systemd/system/multi-user.target.wants/cron.service",
                "etc/systemd/system/sockets.target.wants/ssh.socket",
                "etc/systemd/system/timers.target.wants/certbot.timer",
                "etc/systemd/system/graphical.target.requires/tunnel@home.service",
                // Its package was updated, and one with a link of its own was installed.
                "usr/lib/systemd/system/multi-user.target.wants/getty.target",
                "usr/lib/systemd/system/multi-user.target.wants/added.service",
                // Not for a start of the computer.
                "etc/systemd/system/suspend.target.wants/before-sleep.service",
                "etc/systemd/system/multi-user.target.wants/not a unit.service",
                "etc/systemd/system/multi-user.target.wants/no-instance@.service",
            ],
        );
        assert_eq!(
            disks.turned_on(),
            [
                "added.service",
                "certbot.timer",
                "cron.service",
                "postgresql.service",
                "ssh.socket",
                "tunnel@home.service",
            ]
        );
    }

    #[test]
    fn l_fr3_what_the_image_turned_on_is_hidden_and_what_it_needs_early_is_not() {
        let disks = Disks::new(
            "kept-down",
            &[
                "etc/systemd/system/multi-user.target.wants/cron.service",
                "etc/systemd/system/sockets.target.wants/ssh.socket",
                "etc/systemd/system/sysinit.target.wants/apparmor.service",
                "etc/systemd/system/dbus-org.freedesktop.Avahi.service",
                "etc/systemd/system/syslog.service",
            ],
            &[],
        );
        let hidden = kept_down(&disks.0.join("image"));
        let mut hidden: Vec<_> = hidden
            .iter()
            .map(|entry| match entry {
                Entry::Hidden { path } => path.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        hidden.sort_unstable();
        assert_eq!(
            hidden,
            [
                "/etc/systemd/system/dbus-org.freedesktop.Avahi.service",
                "/etc/systemd/system/multi-user.target.wants/cron.service",
                "/etc/systemd/system/sockets.target.wants/ssh.socket",
            ]
        );
        assert!(disks.turned_on().is_empty());
    }

    #[test]
    fn l_fr3_a_service_that_would_hold_up_the_start_comes_after_it() {
        let disks = Disks::new(
            "early",
            &["etc/systemd/system/sysinit.target.wants/apparmor.service"],
            &[
                "etc/systemd/system/sysinit.target.wants/haveged.service",
                "etc/systemd/system/local-fs.target.wants/srv.mount",
            ],
        );
        assert_eq!(disks.turned_on(), ["haveged.service"]);
        assert_eq!(
            moved(&disks.0.join("user")),
            [Entry::Mask {
                path: "/run/systemd/system.control/sysinit.target.wants/haveged.service".into()
            }]
        );
    }

    #[test]
    fn l_fr3_a_service_with_a_script_alone_starts_and_one_with_a_unit_goes_by_that() {
        let disks = Disks::new(
            "scripts",
            &["usr/lib/systemd/system/cron.service"],
            &[
                "etc/rc2.d/S01old-server",
                "etc/rc3.d/S01old-server",
                "etc/rc2.d/S20other.sh",
                "etc/rc2.d/K01turned-off",
                "etc/rc2.d/S01cron",
            ],
        );
        assert_eq!(disks.turned_on(), ["old-server.service", "other.service"]);
    }

    #[test]
    fn l_fr3_a_user_whose_services_run_without_a_session_has_them() {
        let disks = Disks::new("linger", &[], &[]);
        let folder = disks.0.join("user/var/lib/systemd/linger");
        fs::create_dir_all(&folder).unwrap();
        assert!(disks.turned_on().is_empty());
        fs::write(folder.join("me"), "").unwrap();
        assert_eq!(disks.turned_on(), ["systemd-logind.service"]);
    }
}
