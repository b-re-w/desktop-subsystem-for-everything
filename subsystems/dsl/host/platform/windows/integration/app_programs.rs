//! Each app's own program for its processes, for Windows' task manager, its firewall and whatever else goes
//! by the file a process runs from: the app's name and icon, and `(DSL)` behind the name of the file.
//!
//! The kernel's process asks which program the first process of an app runs from ([`AppPrograms::serve`]).
//! The programs are made by DSL's small service, which has the rights for it (`dsl_host_admin`): as the
//! user installs an app, and for the apps of the image as each first runs. Nothing depends on them. Without
//! the service, or when it takes too long, a process runs from the one program that all of them did.
//!
//! What is to be made is made by a thread that is there only while something is, and only it has a connection
//! to the service, which ends with that.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use dsl_host_admin::{DSL, PLACE};
use dsx_admin_protocol::types::{KeepApps, ShowApp};
use dsx_apps::admin::host::{apps_with_programs, ask, made};
use dsx_apps::admin::{app_key, Asks, LARGEST_ICON, LONGEST_NAME};
use dsx_protocol::guest_programs::{serve, Said};
use dsx_protocol::host_api::types::GuestProgram;
use dsx_transport::Connection;

use super::menu::{host::icon_pngs, Told};
use super::{lock, say, BUILD};

/// How long an app may wait for its program. Once one waited in vain, none waits again: what takes that long
/// is made for the next time the app starts.
const WAIT: Duration = Duration::from_secs(5);

/// How long the service may take for one app while nobody waits.
const PATIENT: Duration = Duration::from_secs(60);

/// How large a picture in the task manager's list is at the most, in pixels: 16 at a scale of 300 percent.
const ROW: u32 = 48;

/// An app, by its distribution and its id there.
type Key = (String, String);

/// An app as its programs show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shows {
    label: String,
    icon_png: Vec<u8>,
    /// The same for the programs without a window.
    small_icon_png: Vec<u8>,
}

/// Where the programs are.
pub trait Files: Send + Sync {
    /// The program of the app's processes, if it is there as it should be.
    fn made(&self, app: &Key, shows: &Shows) -> Option<PathBuf>;
    /// The apps that have programs.
    fn all(&self) -> BTreeSet<Key>;
    /// The pictures of an app: the largest one, and one for a row of a list.
    fn icons(&self, app: &Key) -> (Vec<u8>, Vec<u8>);
    /// What makes and removes them, which is asked for only when there is something to do.
    fn service(&self) -> Result<Box<dyn Service>, String>;
}

/// Each says what is not as it should be and keeps nobody from the rest.
pub trait Service {
    fn show(&mut self, app: &Key, shows: Shows) -> Result<Vec<String>, String>;
    /// Only `apps` of the distribution have programs.
    fn keep(&mut self, distribution: &str, apps: Vec<String>) -> Result<Vec<String>, String>;
}

enum Job {
    Make(Key),
    /// Removes the programs of apps that are not installed.
    Clear,
}

#[derive(Default)]
struct State {
    /// What each app is called, by the apps that are installed.
    labels: BTreeMap<Key, String>,
    distributions: BTreeSet<String>,
    jobs: VecDeque<Job>,
    works: bool,
    /// Raised with each news, so that whoever looks in between misses none.
    news: u64,
    /// What went wrong with an app's, until it is another.
    refused: BTreeMap<Key, String>,
    /// An app waited in vain.
    late: bool,
}

pub struct AppPrograms {
    files: Box<dyn Files>,
    state: Mutex<State>,
    /// Something of the state is another.
    changed: Condvar,
    answers: AtomicU64,
    wait: Duration,
}

impl AppPrograms {
    /// `told` is what the menu had when it was opened.
    pub fn new(state: &Path, told: Told) -> Result<Arc<Self>, String> {
        let own = std::env::current_exe().map_err(|why| why.to_string())?;
        let folder = own.parent().ok_or("this program is in no folder")?;
        let user = dsx_base::user::current_user_sid().map_err(|why| why.to_string())?;
        let files = Installed {
            folder: folder.to_owned(),
            user,
            state: state.to_owned(),
        };
        Ok(Self::with(Box::new(files), WAIT, told))
    }

    fn with(files: Box<dyn Files>, wait: Duration, told: Told) -> Arc<Self> {
        let state = State {
            labels: told.labels,
            distributions: told.distributions,
            ..State::default()
        };
        Arc::new(Self {
            files,
            state: Mutex::new(state),
            changed: Condvar::new(),
            answers: AtomicU64::default(),
            wait,
        })
    }

    /// The menu has other apps, or shows them otherwise.
    pub fn told(self: &Arc<Self>, told: Told) {
        let mut state = lock(&self.state);
        let is_other = |app: &Key, label: &String| state.labels.get(app) != Some(label);
        let others: Vec<Key> = (told.labels.iter())
            .filter(|(app, label)| is_other(app, label))
            .map(|(app, _)| app.clone())
            .collect();
        let gone = (state.labels.keys()).any(|app| !told.labels.contains_key(app))
            || !state.distributions.is_subset(&told.distributions);
        state.labels = told.labels;
        state.distributions = told.distributions;
        for app in others.iter().chain(&told.installed) {
            state.refused.remove(app);
        }
        state.jobs.extend(told.installed.into_iter().map(Job::Make));
        if gone || told.whole {
            state.jobs.push_back(Job::Clear);
        }
        self.work(&mut state);
        state.news += 1;
        drop(state);
        self.changed.notify_all();
    }

    /// Has a thread do the jobs, if there are any and none does.
    fn work(self: &Arc<Self>, state: &mut State) {
        if state.works || state.jobs.is_empty() {
            return;
        }
        let own = Arc::clone(self);
        let begun = std::thread::Builder::new()
            .name("app programs".into())
            .spawn(move || own.each_job());
        match begun {
            Ok(_) => state.works = true,
            Err(why) => {
                state.jobs.clear();
                say(&format!("the apps get no programs of their own: {why}"));
            }
        }
    }

    fn each_job(&self) {
        let mut service: Option<Box<dyn Service>> = None;
        loop {
            let job = {
                let mut state = lock(&self.state);
                let job = state.jobs.pop_front();
                state.works = job.is_some();
                job
            };
            match job {
                None => return,
                Some(Job::Make(app)) => {
                    let made = self.make(&app, &mut service);
                    let mut state = lock(&self.state);
                    if let Err(why) = made {
                        say(&format!("{} has no program of its own: {why}", app.1));
                        state.refused.insert(app, why);
                    }
                    state.news += 1;
                    drop(state);
                    self.changed.notify_all();
                }
                Some(Job::Clear) => {
                    if let Err(why) = self.clear(&mut service) {
                        say(&format!("programs of apps that are gone stay: {why}"));
                    }
                }
            }
        }
    }

    fn shows(&self, app: &Key) -> Option<Shows> {
        let label = short(lock(&self.state).labels.get(app)?);
        let (icon_png, small_icon_png) = self.files.icons(app);
        Some(Shows {
            label,
            icon_png,
            small_icon_png,
        })
    }

    fn make(&self, app: &Key, service: &mut Option<Box<dyn Service>>) -> Result<(), String> {
        let shows = self.shows(app).ok_or("it is not installed any more")?;
        if self.files.made(app, &shows).is_some() {
            return Ok(());
        }
        let left = self.ask(service, |service| service.show(app, shows.clone()))?;
        for left in left {
            say(&format!("{}: {left}", app.1));
        }
        match self.files.made(app, &shows) {
            Some(_) => Ok(()),
            None => Err("it was made and is not there".to_owned()),
        }
    }

    fn clear(&self, service: &mut Option<Box<dyn Service>>) -> Result<(), String> {
        let made = self.files.all();
        let (gone, kept) = {
            let state = lock(&self.state);
            let gone = made.iter().filter(|app| !state.labels.contains_key(*app));
            let gone: BTreeSet<String> = gone.map(|(of, _)| of.clone()).collect();
            let kept = gone.iter().map(|of| {
                let own = made.iter().filter(|app| app.0 == **of);
                let own = own.filter(|app| state.labels.contains_key(*app));
                own.map(|(_, app)| app.clone()).collect::<Vec<_>>()
            });
            let kept: Vec<_> = kept.collect();
            (gone, kept)
        };
        for (of, apps) in gone.into_iter().zip(kept) {
            for left in self.ask(service, |service| service.keep(&of, apps.clone()))? {
                say(&left);
            }
        }
        Ok(())
    }

    /// Asks the service, once more when the connection to it was closed since the last time.
    fn ask<T>(
        &self,
        service: &mut Option<Box<dyn Service>>,
        asked: impl Fn(&mut dyn Service) -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(mut known) = service.take() {
            if let Ok(done) = asked(&mut *known) {
                *service = Some(known);
                return Ok(done);
            }
        }
        let mut new = self.files.service()?;
        let done = asked(&mut *new)?;
        *service = Some(new);
        Ok(done)
    }

    /// The program of the app that the kernel calls `name`. It waits until that is made, unless an app
    /// waited in vain before.
    fn program(self: &Arc<Self>, name: &str) -> Result<PathBuf, String> {
        let (distribution, id) = name.split_once('/').ok_or("no app is called so")?;
        let app = (distribution.to_owned(), id.to_owned());
        let mut asked = false;
        let deadline = Instant::now() + self.wait;
        loop {
            let news = lock(&self.state).news;
            let made = (self.shows(&app)).and_then(|shows| self.files.made(&app, &shows));
            if let Some(program) = made {
                return Ok(program);
            }
            let mut state = lock(&self.state);
            if let Some(why) = state.refused.get(&app) {
                return Err(why.clone());
            }
            // The guest tells the kernel of the apps right after the host, which may not have all of their
            // entries yet.
            if !asked && state.labels.contains_key(&app) {
                asked = true;
                state.jobs.push_back(Job::Make(app.clone()));
                self.work(&mut state);
            }
            if state.late {
                return Err("its program is made for the next time".to_owned());
            }
            while state.news == news {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    state.late = true;
                    let most = self.wait.as_secs();
                    return Err(format!("its program took more than {most} seconds to make"));
                }
                state = (self.changed.wait_timeout(state, left))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }

    fn answer(self: &Arc<Self>, said: Said) -> GuestProgram {
        let Said::Wants(name) = said else {
            return GuestProgram::default();
        };
        let (program, why) = match self.program(&name) {
            Ok(program) => (program.display().to_string(), String::new()),
            Err(why) => (String::new(), why),
        };
        GuestProgram {
            name,
            program,
            number: self.answers.fetch_add(1, Ordering::Relaxed) + 1,
            why,
            ..Default::default()
        }
    }

    /// Answers one kernel's process, until it is gone.
    pub fn serve(self: &Arc<Self>, connection: Box<dyn Connection>) {
        serve(connection, BUILD, &mut |said| self.answer(said), &say);
    }
}

/// The programs beside this one.
struct Installed {
    folder: PathBuf,
    user: String,
    state: PathBuf,
}

impl Files for Installed {
    fn made(&self, app: &Key, shows: &Shows) -> Option<PathBuf> {
        let key = app_key(&app.0, &app.1);
        let programs = made(
            &DSL,
            &self.folder,
            &self.user,
            &key,
            &shows.label,
            &shows.icon_png,
        );
        programs.map(|programs| programs.process)
    }

    fn all(&self) -> BTreeSet<Key> {
        let all = apps_with_programs(&DSL, &self.folder, &self.user);
        let parts = |key: String| {
            let (distribution, app) = key.split_once('/')?;
            Some((distribution.to_owned(), app.to_owned()))
        };
        all.into_iter().filter_map(parts).collect()
    }

    fn icons(&self, app: &Key) -> (Vec<u8>, Vec<u8>) {
        icon_pngs(&self.state, &app.0, &app.1, LARGEST_ICON, ROW)
    }

    fn service(&self) -> Result<Box<dyn Service>, String> {
        Ok(Box::new(ask(&PLACE, BUILD, PATIENT)?))
    }
}

impl Service for Asks {
    fn show(&mut self, app: &Key, shows: Shows) -> Result<Vec<String>, String> {
        let asked = ShowApp {
            system: app.0.clone(),
            app: app.1.clone(),
            label: shows.label,
            icon_png: shows.icon_png,
            small_icon_png: shows.small_icon_png,
        };
        Asks::show(self, asked, PATIENT)
    }

    fn keep(&mut self, distribution: &str, apps: Vec<String>) -> Result<Vec<String>, String> {
        let asked = KeepApps {
            system: distribution.to_owned(),
            apps,
        };
        Asks::keep(self, asked, PATIENT)
    }
}

/// `label` as a program can have it.
fn short(label: &str) -> String {
    let mut end = label.len().min(LONGEST_NAME);
    while !label.is_char_boundary(end) {
        end -= 1;
    }
    label[..end].to_owned()
}

#[cfg(test)]
#[path = "app_programs_tests.rs"]
mod tests;
