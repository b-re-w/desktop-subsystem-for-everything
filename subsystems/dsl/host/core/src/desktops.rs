//! The desktops that are added to an installed distribution, and share its kernel.
//!
//! There are two kinds. One is a few packages of the distribution. The other is built on the same packages and has
//! programs and files of its own, maybe of another release: these are on a disk of its own, and seen in it
//! alone. With both, the programs that the user installs, the users and the files are the distribution's, and
//! what is installed in one desktop is in all. The guest puts that together (`guest/integration/src/desktop.rs`).
//!
//! Each app of either opens in a window of the host's, so nothing of a desktop itself has to run: its panel,
//! its settings services and its login screen stay off. The packages of a desktop turn services on as they
//! are installed, and those are turned off again. A desktop with files of its own is there from when it
//! is asked for (`dsl start`, an app) until it is stopped, and nothing of it runs before its first app does.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::sync::Mutex;

use dsl_integration_protocol::Distribution;
use dsx_files::bytes::Bytes;
use dsx_files::file_write::replace_on_disk;
use dsx_files::lock::Lock;
use serde_json::{json, Value};

use crate::distros::{self, display_name, Offered, Processor, OFFERED};
use crate::image::erofs;
use crate::install::{self, Computer, Host, Source};
use crate::integration::opener;
use crate::systems::{kernel_of, system_of};
use crate::{commands, layout, settings};

/// What of a distribution's own packages brings a desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brings {
    /// A package of packages, by apt.
    Apt(&'static str),
    /// A group of packages, by dnf.
    Dnf(&'static str),
}

/// How a desktop comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// By packages of the distribution, for each that calls itself so in its `os-release`.
    Packages(&'static [(&'static str, Brings)]),
    /// It has files of its own, of the image with the desktop's id, for a distribution that calls itself this.
    OwnFiles(&'static str),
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
        way: Way::OwnFiles("ubuntu"),
    },
    Desktop {
        id: "gnome",
        name: "GNOME",
        recommended: false,
        way: Way::Packages(&[
            ("ubuntu", Brings::Apt("ubuntu-desktop-minimal")),
            ("debian", Brings::Apt("gnome-core")),
            ("fedora", Brings::Dnf("gnome-desktop")),
        ]),
    },
    Desktop {
        id: "kde",
        name: "KDE Plasma",
        recommended: false,
        way: Way::Packages(&[
            ("ubuntu", Brings::Apt("kde-plasma-desktop")),
            ("debian", Brings::Apt("kde-plasma-desktop")),
            ("fedora", Brings::Dnf("kde-desktop")),
        ]),
    },
    Desktop {
        id: "wildos-0.1",
        name: "Wild OS 0.1 Beta",
        recommended: false,
        way: Way::OwnFiles("debian"),
    },
];

/// What somebody has to know of a desktop before adding it, by its id and by the language.
const NOTICES: &str = include_str!("../../../distros/desktop-notices.json");

impl Desktop {
    /// Whether it has files of its own, which go with it.
    pub fn has_files(&self) -> bool {
        matches!(self.way, Way::OwnFiles(_))
    }

    /// What brings it to a distribution that calls itself `release`, when its packages do.
    fn brought_to(&self, release: Option<&str>) -> Option<Brings> {
        match self.way {
            Way::Packages(all) => (all.iter())
                .find(|(own, _)| Some(*own) == release)
                .map(|(_, brings)| *brings),
            Way::OwnFiles(_) => None,
        }
    }

    /// The distribution that has to be installed for it, where none of those that call themselves `releases` will
    /// do. `None` when one does, or DSL has none for it.
    fn needs(&self, releases: &[String], processor: Processor) -> Option<&'static Offered> {
        let Way::OwnFiles(of) = self.way else {
            return None;
        };
        if releases.iter().any(|one| one == of) {
            return None;
        }
        let fits = |one: &&Offered| one.release == of && distros::pin(one.id, processor).is_some();
        OFFERED.iter().find(fits)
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
        let same = format!(
            "the programs, the users and the files of {distribution} stay as they are with {name}"
        );
        if self.has_files() {
            format!("{same}. The programs that it brings are seen in it alone{more}")
        } else {
            same
        }
    }
}

/// Whether `id` is a desktop with files of its own, which is added to a distribution and is none itself.
pub fn is_desktop(id: &str) -> bool {
    DESKTOPS.iter().any(|one| one.has_files() && one.id == id)
}

/// What somebody is told who installs the desktop `id` as a distribution.
pub fn added_instead(id: &str) -> String {
    let name = display_name(id);
    format!("{name} is a desktop, which is added to a distribution: dsl desktop <distribution> add {id}")
}

/// Whether the packages of the desktop `id` are updated now.
pub fn is_updating(state: &Path, id: &str) -> bool {
    let path = layout::updating_desktop(state, id);
    path.exists() && matches!(Lock::take(&path), Ok(None))
}

/// What the distribution `id` calls itself: the `ID` of its `os-release`, which is known of one that DSL offers
/// and is on the disk of any other.
fn release_of(state: &Path, id: &str) -> Option<String> {
    const FILE: &[u8] = b"/usr/lib/os-release";
    if let Some(offered) = OFFERED.iter().find(|one| one.id == id) {
        return Some(offered.release.to_owned());
    }
    let disk = Mutex::new(File::open(layout::system_disk(state, id)).ok()?);
    let place = erofs::data_of(&disk, FILE).ok()??;
    let length = usize::try_from(place.end - place.start).ok();
    let text = disk.take(place.start, length.filter(|length| *length <= 64 << 10)?);
    let text = String::from_utf8_lossy(&text.ok()?).into_owned();
    let own = text.lines().find_map(|line| line.strip_prefix("ID="))?;
    Some(own.trim().trim_matches(['"', '\'']).to_owned())
}

/// The desktops that the distribution `id`, which calls itself `release`, can have on a processor. One that is
/// a desktop itself has none.
pub fn offered_for(id: &str, release: Option<&str>, processor: Processor) -> Vec<Desktop> {
    if is_desktop(id) {
        return Vec::new();
    }
    let fits = |one: &Desktop| match one.way {
        Way::Packages(_) => one.brought_to(release).is_some(),
        Way::OwnFiles(of) => release == Some(of) && distros::pin(one.id, processor).is_some(),
    };
    DESKTOPS.iter().copied().filter(fits).collect()
}

/// [`offered_for`] a distribution of `state` on this computer.
fn offered_here(state: &Path, id: &str) -> Vec<Desktop> {
    offered_for(id, release_of(state, id).as_deref(), Processor::host())
}

/// What each installed distribution calls itself.
fn releases(state: &Path) -> Vec<String> {
    let installed = install::read_installed(state);
    let all = installed.distributions();
    all.filter_map(|id| release_of(state, id)).collect()
}

/// The desktops that no installed distribution is for, each with the one that is. They are shown with every
/// distribution, as it is there that somebody looks for a desktop.
fn needing_another(state: &Path, id: &str) -> Vec<(Desktop, &'static Offered)> {
    if is_desktop(id) {
        return Vec::new();
    }
    let (releases, processor) = (releases(state), Processor::host());
    let has_image = |one: &&Desktop| distros::pin(one.id, processor).is_some();
    let needs = |one: &Desktop| Some((*one, one.needs(&releases, processor)?));
    DESKTOPS
        .iter()
        .filter(has_image)
        .filter_map(needs)
        .collect()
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
        Way::Packages(_) => packaged.contains(one.id),
        Way::OwnFiles(_) => installed.contains(&system_of(id, one.id)),
    };
    DESKTOPS.iter().copied().filter(is_added).collect()
}

/// The desktop `name` for the distribution `id`, which is installed.
fn find(state: &Path, id: &str, name: &str) -> Result<Desktop, String> {
    check(state, id)?;
    let offered = offered_here(state, id);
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

/// Adds the desktop `name` to the distribution `id`, or to the one that it is for when none is installed, once
/// `agrees` says that this one may be. It is asked with a question for the user.
pub fn add(
    state: &Path,
    id: &str,
    name: &str,
    location: Option<&Path>,
    agrees: impl FnOnce(&str) -> Result<bool, String>,
) -> Result<(), String> {
    let desktop = match find(state, id, name) {
        Ok(desktop) => desktop,
        Err(why) => {
            check(state, id)?;
            let of = of_another(state, name).ok_or(why)?;
            let (title, system) = (of.0.name, of.1);
            let (of, is_there) = match &system {
                Ok(there) => (there.as_str(), true),
                Err(offered) => (offered.id, false),
            };
            let shown = display_name(of);
            if is_there {
                return Err(format!(
                    "{title} is a desktop of {shown}: dsl desktop {of} add {name}"
                ));
            }
            let question = format!(
                "{title} is a desktop of {shown}, which is not installed. Install it first?"
            );
            if !agrees(&question)? {
                return Err(format!("{title} was not added"));
            }
            let pin = distros::offered_pin(of, Processor::host()).map_err(|why| why.to_string())?;
            install::install(state, &pin, Source::default(), &mut Computer::default())?;
            return add(state, of, name, location, |_: &str| Ok(false));
        }
    };
    if added(state, id).contains(&desktop) {
        return Err(format!("{id} has {} already", desktop.name));
    }
    let mut host = Computer::default();
    host.say(&desktop.notice(id));
    match desktop.way {
        Way::OwnFiles(_) => {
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
        Way::Packages(_) if location.is_some() => Err(format!(
            "{} is among the files of {id}, and has no folder of its own",
            desktop.name
        )),
        Way::Packages(_) => {
            let brings = brings(state, id, &desktop)?;
            let _change = install::change(state)?;
            done(commands::run_as_root(state, id, add_line(brings))?, || {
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

/// The desktop `name` that is for another distribution than the one that was named: an installed one by its id, or
/// one that DSL offers.
fn of_another(state: &Path, name: &str) -> Option<(Desktop, Result<String, &'static Offered>)> {
    let desktop = *DESKTOPS.iter().find(|one| one.id == name)?;
    let Way::OwnFiles(of) = desktop.way else {
        return None;
    };
    distros::pin(desktop.id, Processor::host())?;
    let installed = install::read_installed(state);
    let mut all = installed.distributions();
    let there = all.find(|id| release_of(state, id).as_deref() == Some(of));
    let system = match there {
        Some(id) => Ok(id.clone()),
        None => Err(desktop.needs(&[], Processor::host())?),
    };
    Some((desktop, system))
}

/// Has the packages that the desktop `name` of the distribution `id` brought be updated, by their own package
/// manager. What the user installed is not among them, and is updated with the distribution. Nothing of the desktop
/// runs meanwhile, and its files are written by nobody else.
pub fn update(state: &Path, id: &str, name: &str) -> Result<(), String> {
    const LINE: &str = "export DEBIAN_FRONTEND=noninteractive LC_ALL=C; \
                        apt-get update && apt-get -y -o DPkg::Lock::Timeout=600 full-upgrade && \
                        apt-get -y autoremove && apt-get clean";
    check(state, id)?;
    let known = added(state, id).into_iter().find(|one| one.id == name);
    let desktop = known.ok_or_else(|| format!("{id} has no desktop called {name}"))?;
    if !desktop.has_files() {
        return Err(format!(
            "{} is among the packages of {id}, and is updated with them",
            desktop.name
        ));
    }
    let system = system_of(id, desktop.id);
    opener::stop(state, &system, false)?;
    let path = layout::updating_desktop(state, &system);
    let held = Lock::take(&path).map_err(at(&path))?;
    let held = held.ok_or_else(|| format!("{} is updated already", desktop.name))?;
    let ended = commands::run_as_root(state, &system, LINE.to_owned());
    // It starts as a desktop again only once it has ended.
    let stopped = opener::stop(state, &system, false);
    drop(held);
    done(ended?, || format!("{} was not updated", desktop.name))?;
    stopped
}

/// Takes the desktop `name` from the distribution `id`. Its other desktops stay, and so do the programs
/// that the user installed there.
pub fn remove(state: &Path, id: &str, name: &str) -> Result<(), String> {
    check(state, id)?;
    let known = added(state, id).into_iter().find(|one| one.id == name);
    let desktop = known.ok_or_else(|| format!("{id} has no desktop called {name}"))?;
    match desktop.way {
        Way::OwnFiles(_) => install::remove(state, &system_of(id, desktop.id)),
        Way::Packages(_) => {
            let brings = brings(state, id, &desktop)?;
            let _change = install::change(state)?;
            done(
                commands::run_as_root(state, id, remove_line(brings))?,
                || format!("{} was not removed", desktop.name),
            )?;
            let mut all = packaged(state, id);
            all.remove(desktop.id);
            write_packaged(state, id, &all)
        }
    }
}

fn brings(state: &Path, id: &str, desktop: &Desktop) -> Result<Brings, String> {
    let brings = desktop.brought_to(release_of(state, id).as_deref());
    brings.ok_or_else(|| format!("{id} has no packages of {}", desktop.name))
}

fn done(code: i32, what: impl FnOnce() -> String) -> Result<(), String> {
    match code {
        0 => Ok(()),
        code => Err(format!(
            "{} (the distribution's own package manager ended with {code})",
            what()
        )),
    }
}

/// Has the shell of root install what `brings` a desktop, with what that needs, and nothing of it run.
///
/// Only what is named counts as chosen by the user, so that all it brought goes with it: Ubuntu counts what a
/// package of packages brings as chosen too, and dnf knows what came by a group. What starts by itself since
/// then is turned off, except sockets, for which nothing runs until something connects.
fn add_line(brings: Brings) -> String {
    let (before, install) = match brings {
        Brings::Apt(package) => (
            "packages() { dpkg-query -W -f '${db:Status-Status} ${binary:Package}\\n' | \
             sed -n 's/^installed //p' | sort; }; \
             packages > \"$w/had\"; "
                .to_owned(),
            format!(
                "apt-get update && apt-get -y -o DPkg::Lock::Timeout=600 install {package}; code=$?; \
                 packages | comm -13 \"$w/had\" - | grep -vx {package} | \
                 xargs -r apt-mark auto > /dev/null; "
            ),
        ),
        Brings::Dnf(group) => (
            String::new(),
            format!("dnf -y group install {group}; code=$?; "),
        ),
    };
    format!(
        "export DEBIAN_FRONTEND=noninteractive LC_ALL=C; \
         w=$(mktemp -d) || exit 1; trap 'rm -rf \"$w\"' EXIT; \
         started() {{ find /etc/systemd/system /etc/systemd/user -type l \
         '(' -path '*.wants/*' -o -path '*.requires/*' -o -name display-manager.service ')' \
         ! -path '*/sockets.target.wants/*' | sort; }}; \
         {before}started > \"$w/on\"; {install}\
         started | comm -13 \"$w/on\" - > \"$w/new\"; \
         while read -r link; do unit=$(basename \"$(readlink \"$link\")\"); rm -f \"$link\"; \
         systemctl stop \"$unit\" 2> /dev/null; done < \"$w/new\"; \
         systemctl daemon-reload; exit $code"
    )
}

/// Has the shell of root remove what `brings` a desktop, and what nothing else needs of what it brought. What
/// nothing needed before is not the desktop's, and stays.
fn remove_line(brings: Brings) -> String {
    match brings {
        Brings::Apt(package) => format!(
            "export DEBIAN_FRONTEND=noninteractive LC_ALL=C; \
             keep=$(apt-get -s autoremove | sed -n 's/^Remv \\([^ ]*\\).*/\\1/p'); \
             [ -z \"$keep\" ] || apt-mark manual $keep > /dev/null; \
             apt-get -y -o DPkg::Lock::Timeout=600 purge --autoremove {package}; code=$?; \
             [ -z \"$keep\" ] || apt-mark auto $keep > /dev/null; exit $code"
        ),
        // It takes the packages that came by the group alone, with what only they need.
        Brings::Dnf(group) => format!("export LC_ALL=C; dnf -y group remove {group}"),
    }
}

/// Every desktop of the distribution `id` and those it can have, for the settings app. `known` is how each
/// system is, as far as DSL runs.
pub fn shown(state: &Path, id: &str, known: Option<&[Distribution]>) -> Vec<Value> {
    let added = added(state, id);
    let mut all = offered_here(state, id);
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
            Way::OwnFiles(_) => Some(system_of(id, desktop.id)),
            Way::Packages(_) => None,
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
            // Whether it has files of its own, which are deleted with it.
            "own_files": desktop.has_files(),
            // The distribution that is installed first when this is added, as it is a desktop of that one.
            "needs": "",
            // What `dsl start`, `dsl stop` and `dsl shell -d` know it by, when it is a system of its own.
            "system": system.unwrap_or_default(),
            "state": how,
            "problem": now.map(|one| one.problem.as_str()).unwrap_or_default(),
        })
    };
    let others = needing_another(state, id);
    let others = others.iter().map(|(desktop, system)| {
        let mut shown = one(desktop);
        shown["needs"] = system.name.into();
        shown["recommended"] = false.into();
        shown
    });
    all.iter().map(one).chain(others).collect()
}

pub const USAGE: &str =
    "dsl desktop <id> | dsl desktop <id> add [--with-system] [--location <folder>] <name> | \
     dsl desktop <id> update <name> | dsl desktop <id> remove <name>";

/// The word by which whoever adds a desktop agrees that the distribution it is for is installed first.
const WITH_SYSTEM: &str = "--with-system";

/// Asks in the terminal, and takes no answer for a yes, as the question is of what was asked for.
fn ask(question: &str) -> Result<bool, String> {
    if !io::stdin().is_terminal() {
        return Err(format!("{question} {WITH_SYSTEM} says yes"));
    }
    eprint!("{question} [Y/n] ");
    let mut answer = String::new();
    let read = io::stdin().read_line(&mut answer);
    let read = read.map_err(|why| why.to_string())?;
    let answer = answer.trim().to_lowercase();
    Ok(read > 0 && matches!(answer.as_str(), "" | "y" | "yes"))
}

/// Does what the words after `dsl desktop` say, or gives `None` when they say nothing.
pub fn run(state: &Path, words: &[&str]) -> Option<Result<(), String>> {
    let agreed = words.contains(&WITH_SYSTEM);
    let others: Vec<&str> = (words.iter().copied())
        .filter(|word| *word != WITH_SYSTEM)
        .collect();
    if agreed && others.get(1) != Some(&"add") {
        return None;
    }
    let agrees = |question: &str| if agreed { Ok(true) } else { ask(question) };
    Some(match others[..] {
        [id] | [id, "list"] => list(state, id),
        [id, "add", "--location", folder, name] | [id, "add", name, "--location", folder] => {
            add(state, id, name, Some(Path::new(folder)), agrees)
        }
        [id, "add", name] if !name.starts_with('-') => add(state, id, name, None, agrees),
        [id, "update", name] => update(state, id, name),
        [id, "remove", name] => remove(state, id, name),
        _ => return None,
    })
}

fn list(state: &Path, id: &str) -> Result<(), String> {
    check(state, id)?;
    let added = added(state, id);
    for desktop in offered_here(state, id) {
        let mark = if added.contains(&desktop) { "*" } else { " " };
        let note = if desktop.recommended {
            " (recommended)"
        } else {
            ""
        };
        let programs = if desktop.has_files() {
            format!(
                "has the programs you installed and its own, and is `{}`",
                system_of(id, desktop.id)
            )
        } else {
            "has the programs you installed".to_owned()
        };
        println!(
            "{mark} {:<16} {}{note}: {programs}",
            desktop.id, desktop.name
        );
    }
    for (desktop, system) in needing_another(state, id) {
        println!(
            "  {:<16} {}: a desktop of {}, which is installed first",
            desktop.id, desktop.name, system.name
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
        let zorin = offered_for(UBUNTU, Some("ubuntu"), Processor::X86_64)[0];
        assert!(zorin.id.starts_with("zorin") && zorin.recommended);
        assert!(zorin.has_files());
        assert_eq!(DESKTOPS.iter().filter(|one| one.recommended).count(), 1);
        assert!(!pins()
            .iter()
            .any(|pin| pin.id.contains("pro") || pin.url.to_lowercase().contains("-pro")));
    }

    #[test]
    fn x_fr39_both_ways_are_in_one_list_that_says_whose_programs_are_there() {
        let offered = offered_for(UBUNTU, Some("ubuntu"), Processor::X86_64);
        let of = |id: &str| *offered.iter().find(|one| one.id == id).unwrap();
        assert!(!of("gnome").has_files() && !of("kde").has_files());
        assert!(of("zorin-18-core").has_files());
        // What the user installed is in each.
        for desktop in &offered {
            assert!(desktop.notice(UBUNTU).contains("stay as they are"));
        }
        // It is built on Debian's packages, and is a desktop of Debian alone.
        assert!(!offered.iter().any(|one| one.id == "wildos-0.1"));
        let of_debian = offered_for("debian-13", Some("debian"), Processor::X86_64);
        assert!(!of_debian.iter().any(|one| one.id == "zorin-18-core"));
        let wild = *of_debian.iter().find(|one| one.id == "wildos-0.1").unwrap();
        assert!(wild.has_files() && !wild.recommended);
        assert!(wild.name.contains("Beta") && wild.notice("debian-13").contains("is a beta"));
        assert!(!of("zorin-18-core").notice(UBUNTU).contains("beta"));
        // The settings app is written in fourteen languages, and says it in its own.
        let known = wild.known();
        assert_eq!(known.as_object().unwrap().len(), 14);
        assert!(known["ko"].as_str().unwrap().starts_with("베타"));
        assert!(of("zorin-18-core").known().is_null());
        // Zorin OS and Wild OS have no arm64 image.
        let arm = offered_for(UBUNTU, Some("ubuntu"), Processor::Arm64);
        assert!(!arm.is_empty() && !arm.iter().any(Desktop::has_files));
        // Its name says nothing of its packages, and none is its own desktop.
        for release in [None, Some("arch")] {
            assert!(offered_for("ubuntu-mine", release, Processor::X86_64).is_empty());
        }
        assert!(offered_for("zorin-18-core", Some("zorin"), Processor::X86_64).is_empty());
    }

    #[test]
    fn l_fr26_the_packages_of_a_desktop_are_those_of_what_a_distribution_calls_itself() {
        use crate::image::erofs::{About, Kind, Writer};

        let state = state("release", &["mine", "fedora-45", "odd"]);
        let folder = layout::system(&state, "mine");
        std::fs::create_dir_all(&folder).unwrap();
        let out = File::create(layout::system_disk(&state, "mine")).unwrap();
        let mut disk = Writer::new(out).unwrap();
        let text = b"NAME=\"Debian GNU/Linux\"\nID=debian\nID_LIKE=x\n";
        let kind = Kind::File {
            size: text.len() as u64,
            data: &mut &text[..],
        };
        disk.add(b"usr/lib/os-release", About::default(), kind)
            .unwrap();
        disk.finish().unwrap();
        assert_eq!(release_of(&state, "mine").as_deref(), Some("debian"));
        assert_eq!(release_of(&state, "fedora-45").as_deref(), Some("fedora"));
        assert_eq!(release_of(&state, "odd"), None);
        let gnome = |id: &str| {
            let desktop = find(&state, id, "gnome")?;
            brings(&state, id, &desktop)
        };
        assert_eq!(gnome("mine"), Ok(Brings::Apt("gnome-core")));
        assert_eq!(gnome("fedora-45"), Ok(Brings::Dnf("gnome-desktop")));
        assert!(gnome("odd").is_err());
        std::fs::remove_dir_all(state).unwrap();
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
        let add = |id: &str, name: &str, folder: Option<&Path>| {
            let asked = |question: &str| panic!("{question}");
            add(&state, id, name, folder, asked).unwrap_err()
        };
        add("other", "gnome", None);
        assert!(add(ZORIN, "gnome", None).contains("desktop of"));
        assert!(add(UBUNTU, "none", None).contains("gnome"));
        add(UBUNTU, "gnome", Some(Path::new("somewhere")));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn x_fr39_a_desktop_of_a_distribution_that_is_not_there_asks_for_it_first() {
        let state = state("another", &[UBUNTU]);
        let asked = std::cell::RefCell::new(String::new());
        let refuses = |question: &str| {
            question.clone_into(&mut asked.borrow_mut());
            Ok(false)
        };
        let add = |state: &Path| add(state, UBUNTU, "wildos-0.1", None, refuses).unwrap_err();
        assert!(add(&state).contains("not added"));
        assert!(asked.take().contains("desktop of Debian 13"));
        assert_eq!(install::read_installed(&state).ids(), [UBUNTU]);
        let needs = |state: &Path| {
            let all = shown(state, UBUNTU, None);
            let wild = all.iter().find(|one| one["id"] == "wildos-0.1")?;
            Some(wild["needs"].clone())
        };
        assert_eq!(needs(&state), Some(json!("Debian 13")));
        // With a Debian it is a desktop of that, and nobody is asked.
        std::fs::write(layout::installed(&state), format!("{UBUNTU}\ndebian-13\n")).unwrap();
        assert!(add(&state).contains("dsl desktop debian-13 add wildos-0.1"));
        assert!(asked.take().is_empty());
        assert_eq!(needs(&state), None);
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
        write("dnf", "echo \"dnf $*\" >> told");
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
        let told = run(add_line(Brings::Apt("desk")));
        assert!(told.contains("mark auto panel\n"), "{told}");
        let told = run(remove_line(Brings::Apt("desk")));
        let order = [
            "mark manual old",
            "purge --autoremove desk",
            "mark auto old",
        ];
        let places = order.map(|one| told.find(one).unwrap());
        assert!(places.is_sorted(), "{told}");
        let told = run(add_line(Brings::Dnf("desk")));
        assert!(told.starts_with("dnf -y group install desk\n"), "{told}");
        assert!(told.ends_with("systemctl daemon-reload\n"), "{told}");
        let told = run(remove_line(Brings::Dnf("desk")));
        assert_eq!(told, "dnf -y group remove desk\n");
        std::fs::remove_dir_all(state).unwrap();
    }
}
