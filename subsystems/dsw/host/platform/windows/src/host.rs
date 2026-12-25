//! The sandbox's work on a Windows host, for `dsw-host-core`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use dsw_host_core::app::{App, Id, Program};
use dsw_host_core::notice::Notice;
use dsw_host_core::sandbox::{Ended, Platform, Run};
use dsw_view::told::Told;
use dsx_base::ui_language::host::user_language;
use dsx_base::ui_language::UiLanguage;
use dsx_base::user::current_user_sid;
use dsx_base::user_folders::{own_folder, UserFolder};

use crate::container::{Capabilities, Container};
use crate::copies::Copies;
use crate::entries::{id_of, name_of, Entries};
use crate::keys::{self, Notes};
use crate::launch::{Job, Launch};
use crate::offered::Counter;
use crate::store::{self, Folders, Records};
use crate::variables;

/// The name of the library for programs of this computer's processor. Those for the other kinds of
/// programs are beside it.
pub const LIBRARY: &str = "dsw-inside64.dll";

/// The program that installs a package of the system's installer, inside the app's container. Those
/// that call the libraries a package brings for other kinds of programs are beside it.
pub const PACKAGES: &str = "dsw-package.exe";

pub struct Windows {
    /// Where the apps are written down.
    pub records: Records,
    /// What the names of the apps' containers begin with, and the name of the key all theirs are
    /// under.
    pub name: String,
    /// The folder of the libraries the apps' programs are given, of the program that starts them from
    /// the start menu, and of the one that installs packages.
    pub programs: PathBuf,
    /// The folder of the user's start menu.
    pub menu: PathBuf,
    pub show: fn(&Notice) -> Result<bool, String>,
}

impl Windows {
    /// The sandbox of this user, with the libraries beside this program.
    pub fn of_this_user() -> Result<Windows, String> {
        let own = std::env::current_exe().map_err(|why| format!("finding this program: {why}"))?;
        let programs = own.parent().unwrap_or(Path::new("")).to_owned();
        Ok(Windows {
            records: Records(
                own_folder(UserFolder::LocalAppData)?
                    .join("DSW")
                    .join("apps"),
            ),
            name: "DSW".to_owned(),
            programs,
            menu: own_folder(UserFolder::RoamingAppData)?
                .join(r"Microsoft\Windows\Start Menu\Programs"),
            show: crate::notice::show,
        })
    }

    fn container(&self, id: &Id) -> String {
        format!("{}.{id}", self.name.to_lowercase())
    }

    fn job(&self, id: &Id) -> String {
        format!(r"Local\{}", self.container(id))
    }

    fn key(&self, id: &Id) -> String {
        format!(r"Software\{}\{id}", self.name)
    }

    /// What every program of the app is told, before a run adds what is of that run alone.
    fn told(&self, id: &Id, container: &Container, folders: &Folders) -> Result<Told, String> {
        let profile = container.folder()?.to_string_lossy().into_owned();
        let user = current_user_sid().map_err(|why| format!("naming this user: {why}"))?;
        let library = self.programs.join(LIBRARY);
        Ok(Told {
            files: format!(r"{profile}\S"),
            keys: format!(r"\REGISTRY\USER\{user}\{}", self.key(id)),
            user,
            system: folders.system.clone(),
            programs: self.programs.to_string_lossy().into_owned(),
            library: library.to_string_lossy().into_owned(),
            drives: store::drives(),
            app: name_of(&self.name, id),
            profile,
            ..Told::default()
        })
    }

    fn entries(&self, id: &Id) -> Entries<'_> {
        Entries {
            menu: &self.menu,
            programs: &self.programs,
            app: name_of(&self.name, id),
        }
    }

    fn known(&self, id: &Id) -> Result<(Folders, Told), String> {
        let folders = Folders::find()?;
        let told = self.told(id, &Container::of(&self.container(id))?, &folders)?;
        Ok((folders, told))
    }
}

impl Platform for Windows {
    fn records(&self) -> Result<Vec<String>, String> {
        self.records.all()
    }

    fn record(&self, id: &Id) -> Result<Option<String>, String> {
        self.records.read(id)
    }

    fn claim(&self, id: &Id, record: &str) -> Result<bool, String> {
        self.records.claim(id, record)
    }

    fn keep(&self, id: &Id, record: &str) -> Result<(), String> {
        self.records.keep(id, record)
    }

    fn system_folders(&self) -> Result<Vec<String>, String> {
        Ok(Folders::find()?.of_the_system())
    }

    fn make(&self, id: &Id) -> Result<(), String> {
        let folders = Folders::find()?;
        let container = Container::make(&self.container(id))?;
        let told = self.told(id, &container, &folders)?;
        store::make(&told, &folders)?;
        keys::make(&self.key(id), &told.user, &container.sid_text()?)
    }

    fn bring(&self, id: &Id, file: &Path) -> Result<Program, String> {
        let (folders, told) = self.known(id)?;
        store::bring(&told, &folders, file)
    }

    fn installer(&self, file: Program) -> Program {
        if !store::has_ending(Path::new(&file.path), "msi") {
            return file;
        }
        Program {
            path: self.programs.join(PACKAGES).to_string_lossy().into_owned(),
            arguments: format!("install \"{}\"", file.path),
            ..file
        }
    }

    fn show_app(&self, app: &App) -> Result<(), String> {
        let (_, told) = self.known(&app.id)?;
        self.entries(&app.id).show(app, &told)
    }

    fn programs(&self, id: &Id) -> Result<Vec<Program>, String> {
        let (folders, told) = self.known(id)?;
        store::programs(&told, &folders)
    }

    fn run(&self, run: Run, goes_on: &mut dyn FnMut(&Ended) -> bool) -> Result<Ended, String> {
        static RUNS: AtomicU32 = AtomicU32::new(0);
        let Run {
            id,
            program,
            permissions,
            installs,
        } = run;
        let container = Container::of(&self.container(id))?;
        let mut told = self.told(id, &container, &Folders::find()?)?;
        let capabilities = Capabilities::of(permissions)?;
        // Dropped last: whatever else fails, the programs end with it.
        let app = Job::new(Some(&self.job(id)))?;
        let number = RUNS.fetch_add(1, Ordering::Relaxed);
        let run = format!("{}-{number}", std::process::id());
        let notes = format!(r"Notes\{run}");
        told.notes = format!(r"{}\{notes}", told.keys);
        let notes = Notes::new(format!(r"{}\{notes}", self.key(id)))?;
        told.installing = installs;
        told.window_id = id_of(&told.app, program);
        told.folders = permissions.folders.clone();
        let copies = if told.folders.is_empty() {
            None
        } else {
            let copies = Copies::new(&told, &run)?;
            told.copies = copies.path().to_owned();
            Some(copies)
        };
        let counter = if told.folders.is_empty() {
            None
        } else {
            told.short_names = store::show_offered(&told)?;
            // SAFETY: the job is dropped after the counter.
            let counter = unsafe {
                Counter::open(
                    &told.folders,
                    &told.user,
                    &container.sid_text()?,
                    app.handle(),
                )?
            };
            told.pipe = counter.pipe().to_owned();
            Some(counter)
        };
        let variables = variables::of_app(&self.key(id))?;
        let ended = Launch {
            container: &container,
            capabilities: &capabilities,
            app: &app,
            told: &told,
            path: &program.path,
            arguments: &program.arguments,
            folder: &program.folder,
            variables: &variables,
            notes: &notes,
            copies: copies.as_ref(),
        }
        .run(goes_on);
        drop(counter);
        ended
    }

    fn remove(&self, id: &Id) -> Result<(), String> {
        Job::end(&self.job(id))?;
        let container = Container::of(&self.container(id))?;
        // A container that was never made has no folder.
        let folder = container.folder().ok();
        self.entries(id).remove(folder.as_deref())?;
        if let Some(folder) = folder {
            store::remove(&folder.join("S"))?;
        }
        keys::remove(&self.key(id))?;
        container.remove()?;
        self.records.forget(id)
    }

    fn language(&self) -> UiLanguage {
        user_language()
    }

    fn show(&self, notice: &Notice) -> Result<bool, String> {
        (self.show)(notice)
    }
}
