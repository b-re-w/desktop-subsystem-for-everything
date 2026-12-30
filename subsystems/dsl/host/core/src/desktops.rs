//! The desktops that are added to an installed distribution, and share its kernel.
//!
//! There are two kinds. One that is made for the distribution's own release is a few packages of it: the
//! programs, the users and the files are the same with it as without. One that is built on another release
//! has a file system of its own and is a second system on the same kernel ([`crate::systems`]): what is
//! installed in one is not in the other, and the shared folders of the host are the same in both.
//!
//! Each app of either opens in a window of the host's, so nothing of a desktop itself has to run: its panel,
//! its settings services and its login screen stay off. The packages of a desktop turn services on as they
//! are installed, and those are turned off again. A desktop with a file system of its own runs from when it
//! is asked for (`dsl start`, a shell, an app) until it is stopped.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use dsl_integration_protocol::Distribution;
use dsx_files::file_write::replace_on_disk;
use serde_json::{json, Value};

use crate::distros::{self, display_name, Processor, OFFERED};
use crate::install::{self, Computer, Host, Source};
use crate::systems::{kernel_of, system_of};
use crate::{commands, layout, settings};

/// How a desktop comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// This package of the distribution brings it.
    Package(&'static str),
    /// It has a file system of its own, made of the image with the desktop's id.
    OwnFiles,
}

/// A desktop that DSL offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Desktop {
    pub id: &'static str,
    /// Its name as people know it.
    pub name: &'static str,
    pub recommended: bool,
    pub way: Way,
}

/// What DSL offers, the recommended first.
pub const DESKTOPS: &[Desktop] = &[
    Desktop {
        id: "zorin-18-core",
        name: "Zorin OS 18 Core",
        recommended: true,
        way: Way::OwnFiles,
    },
    Desktop {
        id: "gnome",
        name: "GNOME",
        recommended: false,
        way: Way::Package("ubuntu-desktop-minimal"),
    },
    Desktop {
        id: "kde",
        name: "KDE Plasma",
        recommended: false,
        way: Way::Package("kde-plasma-desktop"),
    },
    Desktop {
        id: "wildos-0.1",
        name: "Wild OS 0.1 Beta",
        recommended: false,
        way: Way::OwnFiles,
    },
];

/// What somebody has to know of a desktop before adding it, by its id and by the language.
const NOTICES: &str = include_str!("../../../distros/desktop-notices.json");

impl Desktop {
    /// Whether the programs that are installed in the distribution can be used in it.
    pub fn keeps_programs(&self) -> bool {
        matches!(self.way, Way::Package(_))
    }

    /// What is known of this desktop alone, in the language of each key; null for one with nothing to say.
    /// The settings app shows it in its own language, and this command says it in English.
    fn known(&self) -> Value {
        let all: Value = serde_json::from_str(NOTICES).unwrap_or_default();
        all[self.id].clone()
    }

    /// What somebody has to know before it is added to `distribution`.
    fn notice(&self, distribution: &str) -> String {
        let (name, distribution) = (self.name, display_name(distribution));
        let more = match self.known()["en"].as_str() {
            // What it is part of ends as it does.
            Some(more) => format!(". {}", more.trim_end_matches('.')),
            None => String::new(),
        };
        if self.keeps_programs() {
            format!(
                "the programs, the users and the files of {distribution} stay as they are with {name}"
            )
        } else {
            format!(
                "{name} has a file system of its own: the programs that you installed in {distribution} are \
                 not in it, and have to be installed there again. Both see the shared folders of this \
                 computer{more}"
            )
        }
    }
}

/// Whether the system `id` is a desktop with files of its own, which has its place under a distribution.
/// `dsl install` can still install it as a distribution.
pub fn is_desktop(id: &str) -> bool {
    (DESKTOPS.iter()).any(|one| one.way == Way::OwnFiles && one.id == id)
}

/// The desktops that the distribution `id` can have on a processor. One that is a desktop itself has none.
pub fn offered_for(id: &str, processor: Processor) -> Vec<Desktop> {
    if is_desktop(id) {
        return Vec::new();
    }
    // The packages are Ubuntu's. Of a distribution of the user's own nobody knows whether it has them.
    let is_ubuntu = id.starts_with("ubuntu-") && OFFERED.iter().any(|one| one.id == id);
    let fits = |one: &Desktop| match one.way {
        Way::Package(_) => is_ubuntu,
        Way::OwnFiles => distros::pin(one.id, processor).is_some(),
    };
    DESKTOPS.iter().copied().filter(fits).collect()
}

/// The desktops of the distribution `id` that are packages of it.
fn packaged(state: &Path, id: &str) -> BTreeSet<String> {
    let text = std::fs::read_to_string(layout::desktops(state, id)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

fn write_packaged(state: &Path, id: &str, all: &BTreeSet<String>) -> Result<(), String> {
    let path = layout::desktops(state, id);
    let text: String = all.iter().map(|one| format!("{one}\n")).collect();
    replace_on_disk(&path, text.as_bytes(), "new").map_err(at(&path))
}

fn at(path: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |why| format!("{}: {why}", path.display())
}

/// The desktops that the distribution `id` has.
pub fn added(state: &Path, id: &str) -> Vec<Desktop> {
    let (installed, packaged) = (install::read_installed(state), packaged(state, id));
    let is_added = |one: &Desktop| match one.way {
        Way::Package(_) => packaged.contains(one.id),
        Way::OwnFiles => installed.contains(&system_of(id, one.id)),
    };
    DESKTOPS.iter().copied().filter(is_added).collect()
}

/// The desktop `name` for the distribution `id`, which is installed.
fn find(state: &Path, id: &str, name: &str) -> Result<Desktop, String> {
    check(state, id)?;
    let offered = offered_for(id, Processor::host());
    let known = offered.iter().find(|one| one.id == name).copied();
    known.ok_or_else(|| {
        let names: Vec<_> = offered.iter().map(|one| one.id).collect();
        match names[..] {
            [] => format!("DSL has no desktop for {id}"),
            _ => format!(
                "DSL has no desktop called {name} for {id}; there are {}",
                names.join(", ")
            ),
        }
    })
}

fn check(state: &Path, id: &str) -> Result<(), String> {
    if install::read_installed(state)
        .distributions()
        .any(|one| one == id)
    {
        return Ok(());
    }
    let whose = kernel_of(id);
    Err(if whose == id {
        format!("{id} is not installed")
    } else {
        format!("{id} is a desktop of {whose}, which is what others are added to")
    })
}

/// Adds the desktop `name` to the distribution `id`.
pub fn add(state: &Path, id: &str, name: &str, location: Option<&Path>) -> Result<(), String> {
    let desktop = find(state, id, name)?;
    if added(state, id).contains(&desktop) {
        return Err(format!("{id} has {} already", desktop.name));
    }
    let mut host = Computer::default();
    host.say(&desktop.notice(id));
    match desktop.way {
        Way::OwnFiles => {
            let pin = distros::pin(desktop.id, Processor::host())
                .ok_or_else(|| format!("{} is not for this computer", desktop.name))?;
            let system = system_of(id, desktop.id);
            let source = Source {
                image: None,
                location,
                id: Some(&system),
            };
            install::install(state, &pin, source, &mut host)
        }
        Way::Package(_) if location.is_some() => Err(format!(
            "{} is among the files of {id}, and has no folder of its own",
            desktop.name
        )),
        Way::Package(package) => {
            let _change = install::change(state)?;
            done(commands::run_as_root(state, id, add_line(package))?, || {
                format!("{} was not installed", desktop.name)
            })?;
            let mut all = packaged(state, id);
            all.insert(desktop.id.to_owned());
            write_packaged(state, id, &all)?;
            host.say(&format!(
                "the services that came with {} are off until you turn them on in {id} with \
                 `systemctl enable`",
                desktop.name
            ));
            Ok(())
        }
    }
}

/// Takes the desktop `name` from the distribution `id`. Its other desktops stay, and so do the programs
/// that the user installed there.
pub fn remove(state: &Path, id: &str, name: &str) -> Result<(), String> {
    check(state, id)?;
    let known = added(state, id).into_iter().find(|one| one.id == name);
    let desktop = known.ok_or_else(|| format!("{id} has no desktop called {name}"))?;
    match desktop.way {
        Way::OwnFiles => install::remove(state, &system_of(id, desktop.id)),
        Way::Package(package) => {
            let _change = install::change(state)?;
            done(
                commands::run_as_root(state, id, remove_line(package))?,
                || format!("{} was not removed", desktop.name),
            )?;
            let mut all = packaged(state, id);
            all.remove(desktop.id);
            write_packaged(state, id, &all)
        }
    }
}

fn done(code: i32, what: impl FnOnce() -> String) -> Result<(), String> {
    match code {
        0 => Ok(()),
        code => Err(format!(
            "{} (the distribution's apt ended with {code})",
            what()
        )),
    }
}

/// Has the shell of root install `package` and what it needs, and nothing of it run.
///
/// Only `package` counts as one that the user chose, so that all it brought goes with it: Ubuntu counts
/// what a package of packages brings as chosen too. What starts by itself since then is turned off, except
/// sockets, for which nothing runs until something connects.
fn add_line(package: &str) -> String {
    format!(
        "export DEBIAN_FRONTEND=noninteractive LC_ALL=C; \
         w=$(mktemp -d) || exit 1; trap 'rm -rf \"$w\"' EXIT; \
         packages() {{ dpkg-query -W -f '${{db:Status-Status}} ${{binary:Package}}\\n' | \
         sed -n 's/^installed //p' | sort; }}; \
         started() {{ find /etc/systemd/system /etc/systemd/user -type l \
         '(' -path '*.wants/*' -o -path '*.requires/*' -o -name display-manager.service ')' \
         ! -path '*/sockets.target.wants/*' | sort; }}; \
         packages > \"$w/had\"; started > \"$w/on\"; \
         apt-get update && apt-get -y -o DPkg::Lock::Timeout=600 install {package}; code=$?; \
         packages | comm -13 \"$w/had\" - | grep -vx {package} | xargs -r apt-mark auto > /dev/null; \
         started | comm -13 \"$w/on\" - > \"$w/new\"; \
         while read -r link; do unit=$(basename \"$(readlink \"$link\")\"); rm -f \"$link\"; \
         systemctl stop \"$unit\" 2> /dev/null; done < \"$w/new\"; \
         systemctl daemon-reload; exit $code"
    )
}

/// Has the shell of root remove `package` and what nothing else needs of what it brought. What nothing
/// needed before is not the desktop's, and stays.
fn remove_line(package: &str) -> String {
    format!(
        "export DEBIAN_FRONTEND=noninteractive LC_ALL=C; \
         keep=$(apt-get -s autoremove | sed -n 's/^Remv \\([^ ]*\\).*/\\1/p'); \
         [ -z \"$keep\" ] || apt-mark manual $keep > /dev/null; \
         apt-get -y -o DPkg::Lock::Timeout=600 purge --autoremove {package}; code=$?; \
         [ -z \"$keep\" ] || apt-mark auto $keep > /dev/null; exit $code"
    )
}

/// Every desktop of the distribution `id` and those it can have, for the settings app. `known` is how each
/// system is, as far as DSL runs.
pub fn shown(state: &Path, id: &str, known: Option<&[Distribution]>) -> Vec<Value> {
    let added = added(state, id);
    let mut all = offered_for(id, Processor::host());
    // One that a later DSL does not offer any more can still be removed.
    all.extend(
        added
            .iter()
            .filter(|one| !all.contains(one))
            .copied()
            .collect::<Vec<_>>(),
    );
    let one = |desktop: &Desktop| {
        let system = match desktop.way {
            Way::OwnFiles => Some(system_of(id, desktop.id)),
            Way::Package(_) => None,
        };
        let is_added = added.contains(desktop);
        let now = (known.into_iter().flatten()).find(|one| Some(&one.id) == system.as_ref());
        let how = match (&system, is_added) {
            (Some(_), true) => now.map_or("stopped", |one| settings::word(one.state())),
            _ => "",
        };
        json!({
            "id": desktop.id,
            "name": desktop.name,
            "recommended": desktop.recommended,
            "notice": desktop.known(),
            "added": is_added,
            // Whether the programs of the distribution are in it.
            "keeps_programs": desktop.keeps_programs(),
            // What `dsl start`, `dsl stop` and `dsl shell -d` know it by, when it is a system of its own.
            "system": system.unwrap_or_default(),
            "state": how,
            "problem": now.map(|one| one.problem.as_str()).unwrap_or_default(),
        })
    };
    all.iter().map(one).collect()
}

pub const USAGE: &str = "dsl desktop <id> | dsl desktop <id> add [--location <folder>] <name> | \
     dsl desktop <id> remove <name>";

/// Does what the words after `dsl desktop` say, or gives `None` when they say nothing.
pub fn run(state: &Path, words: &[&str]) -> Option<Result<(), String>> {
    Some(match words {
        [id] | [id, "list"] => list(state, id),
        [id, "add", "--location", folder, name] | [id, "add", name, "--location", folder] => {
            add(state, id, name, Some(Path::new(folder)))
        }
        [id, "add", name] if !name.starts_with('-') => add(state, id, name, None),
        [id, "remove", name] => remove(state, id, name),
        _ => return None,
    })
}

fn list(state: &Path, id: &str) -> Result<(), String> {
    check(state, id)?;
    let added = added(state, id);
    for desktop in offered_for(id, Processor::host()) {
        let mark = if added.contains(&desktop) { "*" } else { " " };
        let note = if desktop.recommended {
            " (recommended)"
        } else {
            ""
        };
        let programs = if desktop.keeps_programs() {
            "has the programs you installed".to_owned()
        } else {
            format!(
                "has programs of its own, and is `{}`",
                system_of(id, desktop.id)
            )
        };
        println!(
            "{mark} {:<16} {}{note}: {programs}",
            desktop.id, desktop.name
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::distros::pins;
    use std::path::PathBuf;

    const UBUNTU: &str = "ubuntu-26.04";
    const ZORIN: &str = "ubuntu-26.04+zorin-18-core";

    /// The folder of a state with these systems.
    fn state(name: &str, ids: &[&str]) -> PathBuf {
        let state = std::env::temp_dir().join(format!("dsl-de-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        for id in ids {
            std::fs::create_dir_all(layout::distribution(&state, id)).unwrap();
        }
        std::fs::write(layout::installed(&state), ids.join("\n")).unwrap();
        state
    }

    #[test]
    fn l_fr2_zorin_os_core_is_recommended_among_the_desktops_and_pro_is_not_offered() {
        let zorin = offered_for(UBUNTU, Processor::X86_64)[0];
        assert!(zorin.id.starts_with("zorin") && zorin.recommended);
        assert_eq!(zorin.way, Way::OwnFiles);
        assert_eq!(DESKTOPS.iter().filter(|one| one.recommended).count(), 1);
        assert!(!pins()
            .iter()
            .any(|pin| pin.id.contains("pro") || pin.url.to_lowercase().contains("-pro")));
    }

    #[test]
    fn x_fr39_both_ways_are_in_one_list_that_says_whose_programs_are_there() {
        let offered = offered_for(UBUNTU, Processor::X86_64);
        let of = |id: &str| *offered.iter().find(|one| one.id == id).unwrap();
        assert!(of("gnome").keeps_programs() && of("kde").keeps_programs());
        assert!(!of("zorin-18-core").keeps_programs());
        assert!(of("zorin-18-core").notice(UBUNTU).contains("again"));
        let wild = of("wildos-0.1");
        assert!(!wild.keeps_programs() && !wild.recommended);
        assert!(wild.name.contains("Beta") && wild.notice(UBUNTU).contains("is a beta"));
        assert!(!of("zorin-18-core").notice(UBUNTU).contains("beta"));
        // The settings app is written in fourteen languages, and says it in its own.
        let known = wild.known();
        assert_eq!(known.as_object().unwrap().len(), 14);
        assert!(known["ko"].as_str().unwrap().starts_with("베타"));
        assert!(of("zorin-18-core").known().is_null());
        // Zorin OS and Wild OS have no arm64 image.
        let arm = offered_for(UBUNTU, Processor::Arm64);
        assert!(!arm.is_empty() && arm.iter().all(Desktop::keeps_programs));
        // Nobody knows the packages of a distribution that was imported, and none is its own desktop.
        for id in ["mine", "ubuntu-mine", "zorin-18-core"] {
            let offered = offered_for(id, Processor::X86_64);
            assert!(!offered.iter().any(|one| one.keeps_programs()), "{id}");
        }
        assert!(offered_for("zorin-18-core", Processor::X86_64).is_empty());
    }

    #[test]
    fn x_fr39_a_desktop_is_shown_under_its_distribution_with_how_it_is() {
        let state = state("shown", &[UBUNTU, ZORIN]);
        write_packaged(&state, UBUNTU, &BTreeSet::from(["kde".to_owned()])).unwrap();
        let added: Vec<_> = added(&state, UBUNTU).iter().map(|one| one.id).collect();
        assert_eq!(added, ["zorin-18-core", "kde"]);
        let known = [Distribution {
            id: ZORIN.into(),
            state: dsl_integration_protocol::DistributionState::Running as i32,
            problem: String::new(),
            disks: Vec::new(),
        }];
        let all = shown(&state, UBUNTU, Some(&known));
        let of = |id: &str| all.iter().find(|one| one["id"] == id).unwrap();
        assert_eq!(of("zorin-18-core")["state"], "running");
        assert_eq!(of("zorin-18-core")["system"], ZORIN);
        assert_eq!(
            (&of("kde")["added"], &of("kde")["state"]),
            (&json!(true), &json!(""))
        );
        assert_eq!(of("gnome")["added"], false);
        // Nothing is known of it while DSL does not run. The list has it elsewhere on arm64, which has
        // no image of it.
        let all = shown(&state, UBUNTU, None);
        let zorin = all.iter().find(|one| one["id"] == "zorin-18-core");
        assert_eq!(zorin.unwrap()["state"], "stopped");
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn x_fr39_a_desktop_that_is_removed_leaves_the_distribution_and_the_others() {
        let state = state("removed", &[UBUNTU, "mine", "mine+zorin-18-core", ZORIN]);
        let file = |id: &str| layout::distribution(&state, id).join(layout::FILES);
        for id in [UBUNTU, "mine", "mine+zorin-18-core", ZORIN] {
            std::fs::write(file(id), id).unwrap();
        }
        remove(&state, UBUNTU, "zorin-18-core").unwrap();
        assert!(!layout::distribution(&state, ZORIN).exists());
        assert!(remove(&state, UBUNTU, "zorin-18-core").is_err());
        for id in [UBUNTU, "mine", "mine+zorin-18-core"] {
            assert_eq!(std::fs::read_to_string(file(id)).unwrap(), id);
        }
        // With the distribution go its desktops, which have no kernel then.
        install::remove(&state, "mine").unwrap();
        assert_eq!(install::read_installed(&state).ids(), [UBUNTU]);
        assert!(!layout::distribution(&state, "mine+zorin-18-core").exists());
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn x_fr39_a_desktop_is_added_to_a_distribution_alone() {
        let state = state("alone", &[UBUNTU, ZORIN]);
        assert!(add(&state, "other", "gnome", None).is_err());
        assert!(add(&state, ZORIN, "gnome", None)
            .unwrap_err()
            .contains("desktop of"));
        assert!(add(&state, UBUNTU, "none", None)
            .unwrap_err()
            .contains("gnome"));
        let folder = Some(Path::new("somewhere"));
        assert!(add(&state, UBUNTU, "gnome", folder).is_err());
        std::fs::remove_dir_all(state).unwrap();
    }

    /// The lines with programs of the test's in place of the distribution's.
    #[cfg(target_os = "linux")]
    #[test]
    fn x_fr39_what_a_desktops_packages_bring_goes_with_it_and_nothing_else() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let state = state("apt", &[]);
        let write = |name: &str, text: &str| {
            let place = state.join(name);
            std::fs::write(
                &place,
                format!("#!/bin/sh\ncd '{}'\n{text}\n", state.display()),
            )
            .unwrap();
            std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        write("dpkg-query", "sed 's/^/installed /' packages");
        write(
            "apt-get",
            "case \"$*\" in *autoremove) echo 'Remv old [1]';; \
             *install*) printf 'desk\\npanel\\n' >> packages;; esac; echo \"$*\" >> told",
        );
        write("apt-mark", "echo \"mark $*\" >> told");
        write("systemctl", "echo \"systemctl $*\" >> told");
        write("find", "true");
        std::fs::write(state.join("packages"), "mine\nold\n").unwrap();
        let path = format!("{}:{}", state.display(), std::env::var("PATH").unwrap());
        let run = |line: String| {
            let _ = std::fs::remove_file(state.join("told"));
            let ran = Command::new("/bin/sh")
                .args(["-c", &line])
                .env("PATH", &path)
                .status();
            assert!(ran.unwrap().success());
            std::fs::read_to_string(state.join("told")).unwrap()
        };
        let told = run(add_line("desk"));
        assert!(told.contains("mark auto panel\n"), "{told}");
        let told = run(remove_line("desk"));
        let order = [
            "mark manual old",
            "purge --autoremove desk",
            "mark auto old",
        ];
        let places = order.map(|one| told.find(one).unwrap());
        assert!(places.is_sorted(), "{told}");
        std::fs::remove_dir_all(state).unwrap();
    }
}
