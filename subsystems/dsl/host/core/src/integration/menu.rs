//! The entries of the guest's apps in the host's start menu.
//!
//! The guest sends all its apps when it starts and what a package changed after that. Only what
//! is not as it was is written, and an app's image is dropped once its file is: what stays in
//! memory, and in a file of the state, is which entry is of which app. An entry stays while DSL
//! does not run, since opening it starts DSL.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use dsl_integration_protocol::{desktop_id, localized, App, Apps};
use dsx_base::number::number;
use dsx_base::sandbox;
use dsx_base::ui_language::UiLanguage;
use dsx_files::file_names::{file_stem, free_name};
use prost::Message;

use super::{is_sandbox, say};
use crate::layout;

#[cfg(windows)]
#[path = "../../../platform/windows/integration/menu.rs"]
pub mod host;
#[cfg(target_os = "linux")]
#[path = "../../../platform/linux/integration/menu.rs"]
pub mod host;
#[cfg(target_os = "macos")]
#[path = "../../../platform/macos/integration/menu.rs"]
pub mod host;

/// Raised when an entry is written another way than before, so that every entry is made anew.
const WRITTEN: u32 = 1;

/// The program an entry runs, beside this one.
pub const OPENER: &str = "dsl-open";

/// An app as the host shows it.
pub struct Shown<'a> {
    /// What the host's desktop knows it by ([`desktop_id`]).
    pub id: String,
    /// The name of its entry's file, without an ending.
    pub file: String,
    pub distribution: &'a str,
    pub app: &'a App,
    /// Its name in the user's language, with everything that tells it from another.
    pub label: String,
    /// What it is, in the user's language.
    pub comment: String,
    /// What follows its own name in every language ([`Names::after`]).
    pub names: &'a Names,
    /// The program an entry runs.
    pub opener: &'a Path,
    /// The state the program is told of; `None` for the user's own, which it finds.
    pub state: Option<&'a Path>,
}

impl Shown<'_> {
    /// What the entry's program is given before the files.
    pub fn arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        if let Some(state) = self.state {
            arguments.extend(["--state".to_owned(), state.display().to_string()]);
        }
        arguments.extend([self.distribution.to_owned(), self.app.id.clone()]);
        arguments
    }
}

/// How the host shows names.
pub struct Names {
    /// The name of the app's distribution, when there is another it could be of.
    distribution: Option<String>,
    sandbox: bool,
}

impl Names {
    /// `name` with what tells the app from another of that name.
    pub fn after(&self, name: &str) -> String {
        let name = match &self.distribution {
            Some(distribution) => format!("{name} ({distribution})"),
            None => name.to_owned(),
        };
        sandbox::app_name(&name, self.sandbox)
    }
}

/// The host's start menu.
pub trait Shell: Send {
    /// Makes the entry of an app, or brings it up to date.
    fn write(&mut self, shown: &Shown<'_>) -> Result<(), String>;
    /// Takes away what [`Shell::write`] made.
    fn remove(&mut self, id: &str, file: &str) -> Result<(), String>;
    /// Whether an entry's file is there.
    fn exists(&self, file: &str) -> bool;
    /// Whether a file of this name is there that is not the entry of the app `id`.
    fn is_taken(&self, file: &str, id: &str) -> bool;
    /// Whether the files are named by [`Shown::id`], and the label is only inside.
    fn by_id(&self) -> bool {
        false
    }
    /// The host's desktop is to look again: called once after any number of changes.
    fn changed(&mut self);
}

/// One entry DSL made.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Made {
    file: String,
    /// What it was made of ([`fingerprint`]).
    of: u64,
    /// What the user calls the app there.
    label: String,
}

/// The apps that have entries, for who shows them elsewhere too.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    /// The name of each, by its distribution and its id.
    pub labels: BTreeMap<(String, String), String>,
    /// The distributions that are installed.
    pub distributions: BTreeSet<String>,
    /// Those that came since the distribution told all it has: the user installed them.
    pub installed: Vec<(String, String)>,
    /// The distribution told all it has.
    pub whole: bool,
}

/// The entries DSL made, by distribution and app.
type Index = BTreeMap<(String, String), Made>;

fn parse(text: &str) -> Index {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t').map(str::to_owned);
            let key = (parts.next()?, parts.next()?);
            let file = parts.next()?;
            let made = Made {
                of: u64::from_str_radix(&parts.next()?, 16).ok()?,
                // One of an earlier DSL has none.
                label: parts.next().unwrap_or_else(|| file.clone()),
                file,
            };
            Some((key, made))
        })
        .collect()
}

fn to_text(index: &Index) -> String {
    index
        .iter()
        .map(|((distribution, app), made)| {
            let label = made.label.replace(char::is_control, " ");
            let (file, of) = (&made.file, made.of);
            format!("{distribution}\t{app}\t{file}\t{of:016x}\t{label}\n")
        })
        .collect()
}

pub struct Menu {
    shell: Box<dyn Shell>,
    /// Where the index is kept; `None` for a test's.
    index_at: Option<PathBuf>,
    index: Index,
    /// The distributions that are installed, each with its name when it has to be told.
    names: BTreeMap<String, Names>,
    language: &'static str,
    opener: PathBuf,
    state: Option<PathBuf>,
    /// The apps of a whole list that is still coming, by distribution.
    seen: BTreeMap<String, BTreeSet<String>>,
}

impl Menu {
    /// The menu of the service that keeps its state in `state`. `names` are the installed
    /// distributions, each with its name when there are several. What is left of one that is no
    /// longer installed goes.
    pub fn open(state: &Path, names: BTreeMap<String, Option<String>>) -> Result<Menu, String> {
        let own = std::env::current_exe().map_err(|why| why.to_string())?;
        let opener = own.with_file_name(format!("{OPENER}{}", std::env::consts::EXE_SUFFIX));
        let usual = crate::places::state();
        let state_told = (usual.as_deref() != Some(state)).then(|| state.to_owned());
        let mut menu = Menu {
            shell: Box::new(host::Host::new(state)?),
            index_at: Some(layout::apps(state).join("index")),
            index: Index::new(),
            names: named(names),
            language: language().tag(),
            opener,
            state: state_told,
            seen: BTreeMap::new(),
        };
        if let Some(path) = &menu.index_at {
            menu.index = parse(&std::fs::read_to_string(path).unwrap_or_default());
        }
        menu.clear_uninstalled();
        Ok(menu)
    }

    /// These are the installed distributions from now on, as in [`Menu::open`]. Gives those that have
    /// another name than before, whose entries are of the old one until their apps are told again.
    pub fn set_installed(&mut self, names: BTreeMap<String, Option<String>>) -> Vec<String> {
        let names = named(names);
        let other = |(id, new): &(&String, &Names)| {
            let old = self.names.get(*id);
            old.is_some_and(|old| old.distribution != new.distribution)
        };
        let renamed = names.iter().filter(other).map(|(id, _)| id.clone());
        let renamed: Vec<String> = renamed.collect();
        self.names = names;
        self.clear_uninstalled();
        renamed
    }

    /// Takes away the entries of distributions that are not installed.
    fn clear_uninstalled(&mut self) {
        let gone: Vec<_> = (self.index.keys())
            .filter(|(distribution, _)| !self.names.contains_key(distribution))
            .cloned()
            .collect();
        if gone.is_empty() {
            return;
        }
        for key in gone {
            self.remove(&key);
        }
        self.finish();
    }

    /// The apps that have entries now.
    pub fn told(&self) -> Told {
        let label = |(key, made): (&(String, String), &Made)| (key.clone(), made.label.clone());
        Told {
            labels: self.index.iter().map(label).collect(),
            distributions: self.names.keys().cloned().collect(),
            ..Told::default()
        }
    }

    /// Takes what the guest says of its apps. Gives what is there then, once the guest said all of a change.
    pub fn take(&mut self, apps: Apps) -> Option<Told> {
        let distribution = apps.distribution;
        if !self.names.contains_key(&distribution) {
            return None;
        }
        let before: BTreeSet<_> = self.index.keys().cloned().collect();
        if apps.whole {
            self.seen.insert(distribution.clone(), BTreeSet::new());
        }
        let mut changed = false;
        for app in &apps.apps {
            if let Some(seen) = self.seen.get_mut(&distribution) {
                seen.insert(app.id.clone());
            }
            changed |= self.show(&distribution, app);
        }
        for app in apps.removed {
            changed |= self.remove(&(distribution.clone(), app));
        }
        let mut whole = false;
        if !apps.more {
            if let Some(seen) = self.seen.remove(&distribution) {
                whole = true;
                let gone: Vec<_> = (self.index.keys())
                    .filter(|(of, app)| *of == distribution && !seen.contains(app))
                    .cloned()
                    .collect();
                for key in gone {
                    changed |= self.remove(&key);
                }
            }
        }
        if changed {
            self.finish();
        }
        let is_first = whole || self.seen.contains_key(&distribution);
        let new = self.index.keys().filter(|key| !before.contains(*key));
        let installed = new.filter(|_| !is_first).cloned().collect();
        (!apps.more).then(|| Told {
            installed,
            whole,
            ..self.told()
        })
    }

    /// Makes the app's entry unless it is there as it should be. Says whether it did.
    fn show(&mut self, distribution: &str, app: &App) -> bool {
        // An id is a file's name: one with a line break or a tab in it is no app's.
        if app.id.is_empty() || app.id.chars().any(char::is_control) {
            return false;
        }
        let Some(names) = self.names.get(distribution) else {
            return false;
        };
        let own = localized(&app.names, self.language);
        let own = if own.is_empty() { &app.id } else { own };
        let label = names.after(own);
        let key = (distribution.to_owned(), app.id.clone());
        let of = self.fingerprint(app, &label);
        let known = self.index.get(&key);
        if known.is_some_and(|made| made.of == of && self.shell.exists(&made.file)) {
            return false;
        }
        let id = desktop_id(distribution, &app.id);
        let stem = file_stem(&label, &id);
        let app_id = app.id.strip_suffix(".desktop").unwrap_or(&app.id);
        let candidates = if self.shell.by_id() {
            vec![id.clone()]
        } else {
            let longer = file_stem(&format!("{stem} ({app_id})"), &id);
            vec![stem, longer, id.clone()]
        };
        let others: BTreeSet<String> = (self.index.iter())
            .filter(|(other, _)| **other != key)
            .map(|(_, made)| made.file.to_lowercase())
            .collect();
        let file = free_name(
            candidates,
            known.map(|made| made.file.as_str()),
            |name| others.contains(name),
            |name| self.shell.is_taken(name, &id),
        );
        let Some(file) = file else {
            say(&format!("{label} has no entry: its names are taken"));
            return false;
        };
        if let Some(old) = known.filter(|made| made.file != file) {
            let old = old.file.clone();
            if let Err(why) = self.shell.remove(&id, &old) {
                say(&format!("the entry {old} stays: {why}"));
            }
        }
        let shown = Shown {
            id,
            file,
            distribution,
            app,
            label,
            comment: localized(&app.comments, self.language).to_owned(),
            names,
            opener: &self.opener,
            state: self.state.as_deref(),
        };
        if let Err(why) = self.shell.write(&shown) {
            say(&format!("{} has no entry: {why}", shown.label));
            return false;
        }
        let (file, label) = (shown.file, shown.label);
        self.index.insert(key, Made { file, of, label });
        true
    }

    /// A number for everything an entry is made of.
    fn fingerprint(&self, app: &App, label: &str) -> u64 {
        let mut bytes = app.encode_to_vec();
        for text in [
            label,
            self.language,
            &self.opener.to_string_lossy(),
            &self
                .state
                .as_deref()
                .unwrap_or(Path::new(""))
                .to_string_lossy(),
            &WRITTEN.to_string(),
        ] {
            bytes.push(0);
            bytes.extend_from_slice(text.as_bytes());
        }
        number(&bytes)
    }

    fn remove(&mut self, key: &(String, String)) -> bool {
        let Some(made) = self.index.remove(key) else {
            return false;
        };
        if let Err(why) = self.shell.remove(&desktop_id(&key.0, &key.1), &made.file) {
            say(&format!("the entry {} stays: {why}", made.file));
        }
        true
    }

    fn finish(&mut self) {
        self.shell.changed();
        let Some(path) = &self.index_at else {
            return;
        };
        let text = to_text(&self.index);
        if let Err(why) = dsx_files::file_write::replace_in_new_folder(path, text.as_bytes(), "new")
        {
            say(&format!("{}: {why}", path.display()));
        }
    }

    /// A menu that is not the host's, for tests.
    #[cfg(test)]
    pub fn nowhere() -> Menu {
        Menu {
            shell: Box::new(tests::Fake::default()),
            index_at: None,
            index: Index::new(),
            names: BTreeMap::new(),
            language: "en",
            opener: "dsl-open".into(),
            state: None,
            seen: BTreeMap::new(),
        }
    }
}

fn named(names: BTreeMap<String, Option<String>>) -> BTreeMap<String, Names> {
    let sandbox = is_sandbox();
    let named = |(id, distribution)| {
        let names = Names {
            distribution,
            sandbox,
        };
        (id, names)
    };
    names.into_iter().map(named).collect()
}

/// What the user calls an app of a distribution: the name of its entry, or the app's own where the host names the
/// entries by that.
pub fn label(state: &Path, distribution: &str, app: &str) -> String {
    let index = std::fs::read_to_string(layout::apps(state).join("index"));
    let index = parse(&index.unwrap_or_default());
    let made = index.get(&(distribution.to_owned(), app.to_owned()));
    made.filter(|made| made.file != desktop_id(distribution, app))
        .map_or_else(|| app.to_owned(), |made| made.file.clone())
}

/// Takes away the entries of distributions that are not among `installed`.
pub fn clear(state: &Path, installed: &[String]) -> Result<(), String> {
    let names = installed.iter().map(|id| (id.clone(), None)).collect();
    Menu::open(state, names).map(drop)
}

/// The language the user's apps are shown in.
pub fn language() -> UiLanguage {
    #[cfg(any(windows, target_os = "macos"))]
    {
        dsx_base::ui_language::host::user_language()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        UiLanguage::from_posix_env(|name| std::env::var(name).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsl_integration_protocol::Localized;
    use std::sync::{Arc, Mutex};

    /// Entries in memory: each file's label, and how often one was written.
    #[derive(Default, Clone)]
    pub struct Fake(Arc<Mutex<(BTreeMap<String, String>, usize)>>);

    impl Shell for Fake {
        fn write(&mut self, shown: &Shown<'_>) -> Result<(), String> {
            let mut kept = self.0.lock().unwrap();
            kept.0.insert(shown.file.clone(), shown.label.clone());
            kept.1 += 1;
            Ok(())
        }
        fn remove(&mut self, _id: &str, file: &str) -> Result<(), String> {
            self.0.lock().unwrap().0.remove(file);
            Ok(())
        }
        fn exists(&self, file: &str) -> bool {
            self.0.lock().unwrap().0.contains_key(file)
        }
        fn is_taken(&self, file: &str, _id: &str) -> bool {
            self.exists(file)
        }
        fn changed(&mut self) {}
    }

    impl Fake {
        fn files(&self) -> Vec<String> {
            self.0.lock().unwrap().0.keys().cloned().collect()
        }
        fn writes(&self) -> usize {
            self.0.lock().unwrap().1
        }
    }

    fn menu(distributions: &[&str], sandbox: bool) -> (Menu, Fake) {
        let fake = Fake::default();
        let several = distributions.len() > 1;
        let names = distributions.iter().map(|id| {
            let distribution = several.then(|| id.to_uppercase());
            let names = Names {
                distribution,
                sandbox,
            };
            ((*id).to_owned(), names)
        });
        let menu = Menu {
            shell: Box::new(fake.clone()),
            names: names.collect(),
            language: "ko",
            ..Menu::nowhere()
        };
        (menu, fake)
    }

    fn app(id: &str, name: &str) -> App {
        let text = |language: &str, text: &str| Localized {
            language: language.into(),
            text: text.into(),
        };
        App {
            id: format!("{id}.desktop"),
            names: vec![text("", "x"), text("ko", name)],
            ..App::default()
        }
    }

    fn whole(distribution: &str, apps: Vec<App>) -> Apps {
        Apps {
            distribution: distribution.into(),
            apps,
            whole: true,
            ..Apps::default()
        }
    }

    #[test]
    fn lfr5_an_app_has_an_entry_by_its_localized_name() {
        let (mut menu, entries) = menu(&["a"], false);
        menu.take(whole(
            "a",
            vec![app("files", "파일"), app("term", "터미널")],
        ));
        assert_eq!(entries.files(), ["터미널", "파일"]);
    }

    #[test]
    fn lfr5_the_distribution_is_told_when_two_are_installed() {
        let (mut menu, entries) = menu(&["a", "b"], true);
        for distribution in ["a", "b"] {
            menu.take(whole(distribution, vec![app("files", "파일")]));
        }
        assert_eq!(
            entries.files(),
            ["파일 (A) (Sandbox)", "파일 (B) (Sandbox)"]
        );
    }

    #[test]
    fn lfr5_a_package_changes_only_its_own_entry() {
        let (mut menu, entries) = menu(&["a"], false);
        let apps = vec![app("files", "파일"), app("term", "터미널")];
        menu.take(whole("a", apps.clone()));
        // The guest starts again and says the same.
        menu.take(whole("a", apps));
        assert_eq!(entries.writes(), 2);
        // Another version has another name.
        menu.take(Apps {
            distribution: "a".into(),
            apps: vec![app("term", "콘솔")],
            removed: vec!["files.desktop".into()],
            ..Apps::default()
        });
        assert_eq!(entries.files(), ["콘솔"]);
        assert_eq!(entries.writes(), 3);
    }

    #[test]
    fn lfr5_an_app_removed_while_dsl_did_not_run_goes_with_the_whole_list() {
        let (mut menu, entries) = menu(&["a"], false);
        menu.take(whole(
            "a",
            vec![app("files", "파일"), app("term", "터미널")],
        ));
        let mut first = whole("a", vec![app("files", "파일")]);
        first.more = true;
        menu.take(first);
        assert_eq!(entries.files().len(), 2);
        menu.take(Apps {
            distribution: "a".into(),
            ..Apps::default()
        });
        assert_eq!(entries.files(), ["파일"]);
    }

    #[test]
    fn l_fr28_who_shows_the_apps_too_hears_their_names_and_which_the_user_installed() {
        let (mut menu, _) = menu(&["a"], false);
        let key = |app: &str| ("a".to_owned(), format!("{app}.desktop"));
        let mut first = whole("a", vec![app("files", "파일")]);
        first.more = true;
        assert_eq!(menu.take(first), None);
        let rest = Apps {
            distribution: "a".into(),
            apps: vec![app("term", "터미널")],
            ..Apps::default()
        };
        let told = menu.take(rest).unwrap();
        assert!(told.whole && told.installed.is_empty());
        assert_eq!(told.labels[&key("term")], "터미널");
        let new = Apps {
            distribution: "a".into(),
            apps: vec![app("vlc", "VLC"), app("term", "콘솔")],
            ..Apps::default()
        };
        let told = menu.take(new).unwrap();
        assert_eq!(told.installed, [key("vlc")]);
        assert_eq!(told.labels.len(), 3);
        // The next service knows them before a distribution says anything.
        let index = parse(&to_text(&menu.index));
        assert_eq!(index, menu.index);
        assert_eq!(index[&key("term")].label, "콘솔");
        let old = parse("a\tfiles.desktop\t파일 (A)\t00000000000000ff\n");
        assert_eq!(old[&key("files")].label, "파일 (A)");
    }

    #[test]
    fn lfr5_two_apps_of_one_name_have_an_entry_each() {
        let (mut menu, entries) = menu(&["a"], false);
        menu.take(whole("a", vec![app("org.x", "파일"), app("org.y", "파일")]));
        assert_eq!(entries.files(), ["파일", "파일 (org.y)"]);
    }

    #[test]
    fn lfr5_the_entries_of_a_removed_distribution_go() {
        let (mut menu, entries) = menu(&["a", "b"], false);
        menu.take(whole("a", vec![app("files", "파일")]));
        menu.take(whole("b", vec![app("files", "파일")]));
        menu.index = parse(&to_text(&menu.index));
        menu.names.remove("a");
        menu.clear_uninstalled();
        assert_eq!(entries.files(), ["파일 (B)"]);
    }

    #[test]
    fn l_fr13_a_distribution_that_comes_or_goes_while_dsl_runs_changes_the_others_names() {
        let (mut menu, entries) = menu(&["a"], false);
        let installed = |ids: &[&str]| -> BTreeMap<String, Option<String>> {
            let several = ids.len() > 1;
            let named = |id: &&str| ((*id).to_owned(), several.then(|| id.to_uppercase()));
            ids.iter().map(named).collect()
        };
        assert_eq!(menu.set_installed(installed(&["a", "b"])), ["a"]);
        menu.take(whole("a", vec![app("files", "파일")]));
        menu.take(whole("b", vec![app("files", "파일")]));
        assert_eq!(entries.files().len(), 2);
        assert_eq!(menu.set_installed(installed(&["b"])), ["b"]);
        assert_eq!(entries.files().len(), 1);
        assert!(menu.set_installed(installed(&["b"])).is_empty());
    }
}
