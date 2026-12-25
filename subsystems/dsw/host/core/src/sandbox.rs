//! Installing, running and removing an app of the sandbox.

use std::path::Path;

use dsx_base::ui_language::UiLanguage;

use dsw_view::paths::same;

use crate::app::{App, Id, Permissions, Program};
use crate::notice::{cannot_run, Need, Notice};

/// A run of one program of an app.
#[derive(Debug, Clone, Copy)]
pub struct Run<'a> {
    pub id: &'a Id,
    pub program: &'a Program,
    pub permissions: &'a Permissions,
    /// Whether the program installs the app.
    pub installs: bool,
}

/// What an installer reads beside itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum With {
    /// Nothing: it is one file, and the app gets a copy of it.
    Nothing,
    /// Files of the folder it is in, which is open to it while it installs, to read.
    ItsFolder,
}

/// How a run ended: with the last program of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ended {
    /// What the program that was started ended with.
    pub code: u32,
    /// The app tried to install a driver, and was ended.
    pub driver: bool,
    /// The app tried to install a service, and was refused it.
    pub service: bool,
}

impl Ended {
    /// What the app cannot do without, when that kept it from running. An installer that goes on
    /// without its service installed an app that works.
    fn need(&self) -> Option<Need> {
        if self.driver {
            Some(Need::Driver)
        } else if self.service && self.code != 0 {
            Some(Need::Service)
        } else {
            None
        }
    }
}

/// What a host does for the sandbox.
pub trait Platform {
    /// What was written down of each app.
    fn records(&self) -> Result<Vec<String>, String>;
    /// What was written down of the app `id`; `None` when there is no such app.
    fn record(&self, id: &Id) -> Result<Option<String>, String>;
    /// Writes down a new app; `false` when there is one with this id.
    fn claim(&self, id: &Id, record: &str) -> Result<bool, String>;
    /// Writes down an app anew. Fails for one that is not there any more.
    fn keep(&self, id: &Id, record: &str) -> Result<(), String>;
    /// The host's folders for its system, its programs and what those keep.
    fn system_folders(&self) -> Result<Vec<String>, String>;
    /// Makes the container of an app, its folder and its key.
    fn make(&self, id: &Id) -> Result<(), String>;
    /// Copies the host's file `file` to the app's own files, and says what program it is there.
    fn bring(&self, id: &Id, file: &Path) -> Result<Program, String>;
    /// What installs `file`: the program itself, or for a package the program that reads it.
    fn installer(&self, file: Program) -> Program;
    /// Shows the app in the host's start menu and in its list of installed apps, as it is now.
    fn show_app(&self, app: &App) -> Result<(), String>;
    /// The programs the app put into the start menu and on the desktop of its own.
    fn programs(&self, id: &Id) -> Result<Vec<Program>, String>;
    /// Runs a program, until it and all it started are gone. When it ended and programs it started
    /// go on, `goes_on` is asked with how it ended, and again each time one more of them is gone,
    /// until it says that nothing more is waited for.
    fn run(&self, run: Run, goes_on: &mut dyn FnMut(&Ended) -> bool) -> Result<Ended, String>;
    /// Ends the app's programs, and removes what the host shows of it, its files, its keys, its container, and last what was
    /// written down of it.
    fn remove(&self, id: &Id) -> Result<(), String>;
    /// The language the user reads.
    fn language(&self) -> UiLanguage;
    /// Shows a notice. `true` when the user chose to open the app in DSW.
    fn show(&self, notice: &Notice) -> Result<bool, String>;
}

/// What came of an app that was installed or run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<T> {
    Done(T),
    /// The app cannot run in the sandbox, and the user was told. `open_in_dsw` is what they chose.
    CannotRun {
        need: Need,
        open_in_dsw: bool,
    },
}

pub struct Sandbox<P>(pub P);

impl<P: Platform> Sandbox<P> {
    /// Every installed app.
    pub fn list(&self) -> Result<Vec<App>, String> {
        let records = self.0.records()?;
        let mut apps: Vec<App> = records.iter().filter_map(|text| App::read(text)).collect();
        apps.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(apps)
    }

    pub fn find(&self, id: &str) -> Result<App, String> {
        let id = self.existing(id)?;
        let text = self.0.record(&id)?.unwrap_or_default();
        App::read(&text).ok_or_else(|| {
            format!("what was written down of {id} cannot be read: remove it and install it again")
        })
    }

    fn existing(&self, id: &str) -> Result<Id, String> {
        let unknown = || format!("no app {id} is installed: `dsw list` shows them");
        let found = Id::new(id).ok_or_else(unknown)?;
        match self.0.record(&found)? {
            Some(_) => Ok(found),
            None => Err(unknown()),
        }
    }

    /// Runs the installer `file` with files and settings of its own. When the app cannot be
    /// installed, nothing of it stays.
    ///
    /// Installers like to start what they installed. `installed` is told of the app as soon as it is
    /// there, and this returns when the last program is gone.
    pub fn install(
        &self,
        file: &Path,
        with: With,
        permissions: Permissions,
        mut installed: impl FnMut(&App),
    ) -> Result<Outcome<App>, String> {
        let name = file
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{} is not a file", file.display()))?;
        let mut app = App {
            id: Id::of_name(&name, |id| !matches!(self.0.record(id), Ok(None))),
            name,
            programs: Vec::new(),
            permissions,
        };
        // Written down first: an installation that is cut off can then be found and removed.
        if !self.0.claim(&app.id, &app.json().to_string())? {
            return Err(format!("{} is being installed already", app.id));
        }
        match self.fill(&mut app, file, with, &mut installed) {
            Ok(Outcome::Done(())) => Ok(Outcome::Done(app)),
            Ok(Outcome::CannotRun { need, open_in_dsw }) => {
                self.0.remove(&app.id)?;
                Ok(Outcome::CannotRun { need, open_in_dsw })
            }
            Err(why) => match self.0.remove(&app.id) {
                Ok(()) => Err(why),
                Err(left) => Err(format!("{why}; and what it left was not removed: {left}")),
            },
        }
    }

    fn fill(
        &self,
        app: &mut App,
        file: &Path,
        with: With,
        installed: &mut dyn FnMut(&App),
    ) -> Result<Outcome<()>, String> {
        self.0.make(&app.id)?;
        let mut permissions = app.permissions.clone();
        let brought = match with {
            With::Nothing => self.0.bring(&app.id, file)?,
            With::ItsFolder => {
                let (folder, installer) = in_its_folder(file)?;
                permissions.open(&folder, false, &self.0.system_folders()?)?;
                installer
            }
        };
        let installer = self.0.installer(brought.clone());
        let id = app.id.clone();
        let mut is_there = false;
        let run = Run {
            id: &id,
            program: &installer,
            permissions: &permissions,
            installs: true,
        };
        // One that only starts the real installer has put nothing into the start menu yet.
        let ended = self.0.run(run, &mut |ended| {
            let programs = match self.0.programs(&id) {
                Ok(programs) if ended.code == 0 && !programs.is_empty() => programs,
                _ => return false,
            };
            app.take(programs);
            is_there = self.keep(app).is_ok();
            if is_there {
                installed(app);
            }
            is_there
        })?;
        if is_there {
            return self.after_install(app, &ended);
        }
        if let Some(need) = ended.need() {
            return self.refuse(&app.name, need);
        }
        app.take(self.0.programs(&app.id)?);
        if app.programs.is_empty() {
            if ended.code != 0 {
                return Err(format!(
                    "{} ended with {} and installed no program",
                    file.display(),
                    ended.code
                ));
            }
            // What a package installs is there, and is started by its path. Only a program can be
            // one that needs no installation.
            if installer == brought {
                app.take(vec![brought]);
                // It goes on needing what is beside it.
                app.permissions = permissions;
            }
        }
        self.keep(app)?;
        Ok(Outcome::Done(()))
    }

    /// Writes `app` down as it is now, and has the host show it.
    fn keep(&self, app: &App) -> Result<(), String> {
        self.0.keep(&app.id, &app.json().to_string())?;
        self.0.show_app(app)
    }

    /// What is left to do for an app that was installed while programs of it went on.
    fn after_install(&self, app: &mut App, ended: &Ended) -> Result<Outcome<()>, String> {
        if ended.driver {
            // The app itself tried, on its first run.
            self.refuse::<()>(&app.name, Need::Driver)?;
        }
        if let Some(now) = self.look_again(&app.id)? {
            *app = now;
        }
        Ok(Outcome::Done(()))
    }

    /// Has the host show the programs that are in the app's start menu now: it may have brought
    /// itself up to date. `None` when the app was removed in the meantime.
    fn look_again(&self, id: &Id) -> Result<Option<App>, String> {
        let Ok(mut app) = self.find(id.as_str()) else {
            return Ok(None);
        };
        let programs = self.0.programs(id)?;
        if !programs.is_empty() && programs != app.programs {
            app.take(programs);
            self.keep(&app)?;
        }
        Ok(Some(app))
    }

    /// Runs the program of the app `id` that is called `program`, or is at that path as the app
    /// sees it. Without a name it is the only one the app has.
    pub fn run(&self, id: &str, program: Option<&str>) -> Result<Outcome<u32>, String> {
        let app = self.find(id)?;
        let by_path;
        let program = match program {
            None => match app.programs.as_slice() {
                [only] => only,
                programs => return Err(several(id, programs)),
            },
            Some(name) => {
                let known = (app.programs.iter())
                    .find(|program| same(&program.name, name) || same(&program.path, name));
                match known {
                    Some(program) => program,
                    None if name.contains('\\') => {
                        by_path = Program {
                            name: app.name.clone(),
                            path: name.to_owned(),
                            ..Program::default()
                        };
                        &by_path
                    }
                    None => return Err(several(id, &app.programs)),
                }
            }
        };
        let run = Run {
            id: &app.id,
            program,
            permissions: &app.permissions,
            installs: false,
        };
        let ended = self.0.run(run, &mut |_| true)?;
        self.look_again(&app.id)?;
        match ended.need() {
            Some(need) => self.refuse(&program.name, need),
            None => Ok(Outcome::Done(ended.code)),
        }
    }

    fn refuse<T>(&self, name: &str, need: Need) -> Result<Outcome<T>, String> {
        let notice = cannot_run(self.0.language(), name, need);
        Ok(Outcome::CannotRun {
            need,
            open_in_dsw: self.0.show(&notice)?,
        })
    }

    /// Removes the app `id` with everything it ever wrote.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        self.0.remove(&self.existing(id)?)
    }

    /// Changes what the app `id` may use, from its next start on.
    pub fn permit(
        &self,
        id: &str,
        change: impl FnOnce(&mut Permissions, &[String]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut app = self.find(id)?;
        change(&mut app.permissions, &self.0.system_folders()?)?;
        self.0.keep(&app.id, &app.json().to_string())
    }
}

/// The folder of the installer `file`, and the installer where it is.
fn in_its_folder(file: &Path) -> Result<(String, Program), String> {
    let file = std::path::absolute(file)
        .map_err(|why| format!("finding the folder of {}: {why}", file.display()))?;
    let text = |part: Option<&std::ffi::OsStr>| {
        let part = part.and_then(|part| part.to_str());
        part.map(str::to_owned)
            .ok_or_else(|| format!("{} has a name that is no text", file.display()))
    };
    let folder = text(file.parent().map(Path::as_os_str))?;
    let installer = Program {
        name: text(file.file_stem())?,
        path: text(Some(file.as_os_str()))?,
        ..Program::default()
    };
    Ok((folder, installer))
}

fn several(id: &str, programs: &[Program]) -> String {
    if programs.is_empty() {
        return format!(
            "{id} has no program in its start menu: say the path of one, as the app sees it"
        );
    }
    let names: Vec<&str> = programs.iter().map(|program| &*program.name).collect();
    format!(
        "say which program of {id}, by its name or its path as the app sees it: {}",
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    use super::*;

    /// A host that has what a test gives it.
    #[derive(Default)]
    struct Host {
        records: RefCell<BTreeMap<String, String>>,
        /// What was made for an app and is there still.
        made: RefCell<Vec<Id>>,
        /// How each run ends, and what the installer leaves in the start menu.
        ends: Ended,
        installs: Vec<Program>,
        /// The start menu each time a program of the run is gone while others go on.
        goes_on: Vec<Vec<Program>>,
        now: RefCell<Option<Vec<Program>>>,
        ran: RefCell<Vec<(String, bool, Permissions)>>,
        /// The names in the host's start menu.
        entries: RefCell<BTreeMap<String, Vec<String>>>,
        shown: RefCell<Vec<Notice>>,
        opens_in_dsw: Cell<bool>,
    }

    impl Platform for Host {
        fn records(&self) -> Result<Vec<String>, String> {
            Ok(self.records.borrow().values().cloned().collect())
        }
        fn record(&self, id: &Id) -> Result<Option<String>, String> {
            Ok(self.records.borrow().get(id.as_str()).cloned())
        }
        fn claim(&self, id: &Id, record: &str) -> Result<bool, String> {
            let is_new = self.record(id)?.is_none();
            if is_new {
                self.keep(id, record)?;
            }
            Ok(is_new)
        }
        fn keep(&self, id: &Id, record: &str) -> Result<(), String> {
            let mut records = self.records.borrow_mut();
            records.insert(id.to_string(), record.to_owned());
            Ok(())
        }
        fn show_app(&self, app: &App) -> Result<(), String> {
            let names = app.programs.iter().map(|program| program.name.clone());
            let mut entries = self.entries.borrow_mut();
            entries.insert(app.id.to_string(), names.collect());
            Ok(())
        }
        fn system_folders(&self) -> Result<Vec<String>, String> {
            Ok(vec![r"C:\Windows".into()])
        }
        fn make(&self, id: &Id) -> Result<(), String> {
            self.made.borrow_mut().push(id.clone());
            Ok(())
        }
        fn bring(&self, _: &Id, file: &Path) -> Result<Program, String> {
            Ok(program(&file.file_stem().unwrap().to_string_lossy()))
        }
        fn installer(&self, file: Program) -> Program {
            if !file.name.starts_with("Package") {
                return file;
            }
            Program {
                arguments: file.path,
                ..program("reader")
            }
        }
        fn programs(&self, _: &Id) -> Result<Vec<Program>, String> {
            let now = self.now.borrow().clone();
            Ok(now.unwrap_or(self.installs.clone()))
        }
        fn run(&self, run: Run, goes_on: &mut dyn FnMut(&Ended) -> bool) -> Result<Ended, String> {
            assert!(self.made.borrow().contains(run.id));
            self.ran.borrow_mut().push((
                run.program.path.clone(),
                run.installs,
                run.permissions.clone(),
            ));
            for menu in &self.goes_on {
                self.now.replace(Some(menu.clone()));
                if goes_on(&self.ends) {
                    break;
                }
            }
            self.now.replace(None);
            Ok(self.ends.clone())
        }
        fn remove(&self, id: &Id) -> Result<(), String> {
            self.made.borrow_mut().retain(|made| made != id);
            self.records.borrow_mut().remove(id.as_str());
            self.entries.borrow_mut().remove(id.as_str());
            Ok(())
        }
        fn language(&self) -> UiLanguage {
            UiLanguage::English
        }
        fn show(&self, notice: &Notice) -> Result<bool, String> {
            self.shown.borrow_mut().push(notice.clone());
            Ok(self.opens_in_dsw.get())
        }
    }

    fn program(name: &str) -> Program {
        Program {
            name: name.into(),
            path: format!(r"C:\Program Files\App\{name}.exe"),
            ..Program::default()
        }
    }

    fn install(host: Host) -> (Sandbox<Host>, Result<Outcome<App>, String>) {
        let sandbox = Sandbox(host);
        let installed = sandbox.install(
            Path::new("App Setup.exe"),
            With::Nothing,
            Permissions::default(),
            |_| {},
        );
        (sandbox, installed)
    }

    fn is_empty(sandbox: &Sandbox<Host>) -> bool {
        sandbox.0.records.borrow().is_empty()
            && sandbox.0.made.borrow().is_empty()
            && sandbox.0.entries.borrow().is_empty()
    }

    #[test]
    fn w_fr11_an_installed_app_runs_with_what_it_is_allowed_and_leaves_nothing() {
        let (sandbox, installed) = install(Host {
            installs: vec![program("App")],
            ..Host::default()
        });
        let Ok(Outcome::Done(app)) = installed else {
            panic!("{installed:?}");
        };
        assert_eq!((app.id.as_str(), &*app.name), ("app-setup", "App"));
        assert_eq!(sandbox.list().unwrap(), std::slice::from_ref(&app));
        sandbox
            .permit("app-setup", |may, kept| may.open(r"D:\Work", true, kept))
            .unwrap();
        assert_eq!(sandbox.run("app-setup", None), Ok(Outcome::Done(0)));
        assert_eq!(sandbox.run("app-setup", Some("app")), Ok(Outcome::Done(0)));
        let ran = sandbox.0.ran.take();
        assert_eq!(ran[0].0, r"C:\Program Files\App\App Setup.exe");
        assert!(ran[0].1 && ran[0].2 == Permissions::default());
        assert_eq!(ran[1].0, r"C:\Program Files\App\App.exe");
        assert!(!ran[1].1);
        assert_eq!(ran[1].2.folders, [(r"D:\Work".to_owned(), true)]);
        sandbox.remove("app-setup").unwrap();
        assert!(is_empty(&sandbox));
        assert!(sandbox.run("app-setup", None).is_err());
        assert!(sandbox.remove("app-setup").is_err());
    }

    #[test]
    fn w_fr11_an_app_is_installed_when_its_installer_ended_though_it_goes_on() {
        // A program that starts the real installer and ends, the installer, and then the app.
        let sandbox = Sandbox(Host {
            goes_on: vec![vec![], vec![program("App")]],
            installs: vec![program("App"), program("Tool")],
            ..Host::default()
        });
        let mut told = Vec::new();
        let file = Path::new("App Setup.exe");
        let installed = sandbox.install(file, With::Nothing, Permissions::default(), |app| {
            assert_eq!(sandbox.list().unwrap(), std::slice::from_ref(app));
            told.push(app.programs.len());
        });
        assert_eq!(told, [1]);
        // What came later is there as well.
        let Ok(Outcome::Done(app)) = installed else {
            panic!("{installed:?}");
        };
        assert_eq!(app.programs.len(), 2);
        assert_eq!(sandbox.list().unwrap(), [app]);
    }

    #[test]
    fn w_fr11_the_host_shows_the_programs_the_app_has_now() {
        let (sandbox, _) = install(Host {
            installs: vec![program("App")],
            ..Host::default()
        });
        let shown = |sandbox: &Sandbox<Host>| sandbox.0.entries.borrow()["app-setup"].clone();
        assert_eq!(shown(&sandbox), ["App"]);
        // It brings itself up to date while it runs.
        let sandbox = Sandbox(Host {
            installs: vec![program("App"), program("Tool")],
            ..sandbox.0
        });
        sandbox.run("app-setup", None).unwrap();
        assert_eq!(shown(&sandbox), ["App", "Tool"]);
        assert_eq!(sandbox.find("app-setup").unwrap().programs.len(), 2);
    }

    #[test]
    fn w_fr11_an_app_removed_while_it_goes_on_stays_removed() {
        let sandbox = Sandbox(Host {
            goes_on: vec![vec![program("App")]],
            ..Host::default()
        });
        let file = Path::new("App Setup.exe");
        sandbox
            .install(file, With::Nothing, Permissions::default(), |app| {
                sandbox.remove(app.id.as_str()).unwrap()
            })
            .unwrap();
        assert!(is_empty(&sandbox));
    }

    #[test]
    fn w_fr11_an_installer_that_fails_leaves_nothing() {
        let (sandbox, installed) = install(Host {
            ends: Ended {
                code: 5,
                ..Ended::default()
            },
            ..Host::default()
        });
        assert!(installed.unwrap_err().contains("ended with 5"));
        assert!(is_empty(&sandbox));
        assert!(sandbox.0.shown.borrow().is_empty());
    }

    #[test]
    fn w_fr11_a_program_that_needs_no_installation_is_the_app() {
        let (sandbox, installed) = install(Host::default());
        let Ok(Outcome::Done(app)) = installed else {
            panic!("{installed:?}");
        };
        assert_eq!(app.programs, [program("App Setup")]);
        assert_eq!(sandbox.run("app-setup", None), Ok(Outcome::Done(0)));
    }

    #[test]
    fn w_fr11_a_package_is_installed_by_what_reads_it_and_is_no_program() {
        for installs in [vec![program("App")], vec![]] {
            let sandbox = Sandbox(Host {
                installs: installs.clone(),
                ..Host::default()
            });
            let file = Path::new("Package.msi");
            let installed = sandbox.install(file, With::Nothing, Permissions::default(), |_| {});
            let Ok(Outcome::Done(app)) = installed else {
                panic!("{installed:?}");
            };
            assert_eq!(sandbox.0.ran.borrow()[0].0, program("reader").path);
            assert_eq!(app.programs, installs);
            // One that shows no program has them all the same.
            assert_eq!(sandbox.run("package", None).is_ok(), !installs.is_empty());
            let by_path = sandbox.run("package", Some(r"C:\Tools\tool.exe"));
            assert_eq!(by_path, Ok(Outcome::Done(0)));
        }
    }

    #[test]
    fn w_fr11_an_installer_of_several_files_reads_its_folder_while_it_installs() {
        let folder = std::path::absolute("disk").unwrap();
        let file = folder.join("App Setup.exe");
        let folder = folder.to_string_lossy().into_owned();
        // What installs nothing is a program that needs the files beside it from then on.
        for (installs, stays_open) in [(vec![program("App")], false), (vec![], true)] {
            let sandbox = Sandbox(Host {
                installs,
                ..Host::default()
            });
            let installed = sandbox.install(&file, With::ItsFolder, Permissions::default(), |_| {});
            if !cfg!(windows) {
                // The folder has no drive there.
                assert!(installed.is_err());
                continue;
            }
            let Ok(Outcome::Done(app)) = installed else {
                panic!("{installed:?}");
            };
            let open = [(folder.clone(), false)];
            let ran = sandbox.0.ran.take();
            assert_eq!(ran[0].0, file.to_string_lossy());
            assert_eq!(ran[0].2.folders, open);
            assert_eq!(app.permissions.folders == open, stays_open);
            assert_eq!(app.permissions.folders.is_empty(), !stays_open);
        }
    }

    #[test]
    fn w_fr11_of_several_programs_the_user_says_which() {
        let (sandbox, _) = install(Host {
            installs: vec![program("One"), program("Two")],
            ..Host::default()
        });
        assert!(sandbox
            .run("app-setup", None)
            .unwrap_err()
            .contains("One, Two"));
        assert!(sandbox.run("app-setup", Some("Three")).is_err());
        assert!(sandbox.run("app-setup", Some("two")).is_ok());
        assert!(sandbox
            .run("app-setup", Some(r"C:\Tools\three.exe"))
            .is_ok());
        assert_eq!(sandbox.0.ran.borrow()[2].0, r"C:\Tools\three.exe");
    }

    #[test]
    fn w_fr12_an_app_that_installs_a_driver_is_told_of_and_offered_in_dsw() {
        for opens in [false, true] {
            let (sandbox, installed) = install(Host {
                ends: Ended {
                    driver: true,
                    ..Ended::default()
                },
                opens_in_dsw: Cell::new(opens),
                ..Host::default()
            });
            let expected = Outcome::CannotRun {
                need: Need::Driver,
                open_in_dsw: opens,
            };
            assert_eq!(installed, Ok(expected));
            assert!(is_empty(&sandbox));
            let shown = sandbox.0.shown.take();
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].open_in_dsw, "Open in DSW");
            assert!(shown[0].heading.contains("App Setup"));
        }
    }

    #[test]
    fn w_fr12_an_installer_that_does_without_its_service_installed_the_app() {
        for (code, is_told) in [(0, false), (1603, true)] {
            let (sandbox, installed) = install(Host {
                ends: Ended {
                    code,
                    service: true,
                    driver: false,
                },
                installs: vec![program("App")],
                ..Host::default()
            });
            assert_eq!(matches!(installed, Ok(Outcome::CannotRun { .. })), is_told);
            assert_eq!(is_empty(&sandbox), is_told);
        }
    }
}
