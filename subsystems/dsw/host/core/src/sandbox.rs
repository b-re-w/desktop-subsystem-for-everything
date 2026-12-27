//! Installing, running and removing an app.
//!
//! The guest is one computer with its own system: an installer runs there as on any other, with that
//! system's own rights, services and drivers, and nothing of it is on the host. The host has what is
//! written down here, and shows the app.

use std::path::Path;

use crate::app::{App, Id, Permissions, Program};
use crate::paths::same;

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
    /// Nothing: it is one file, and the guest gets a copy of it.
    Nothing,
    /// Files of the folder it is in, which is open to it while it installs, to read.
    ItsFolder,
}

/// How a run ended: with the last program of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ended {
    /// What the program that was started ended with.
    pub code: u32,
}

/// What a host keeps and shows of the apps.
pub trait Host {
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
    /// Shows the app in the host's menu of programs and in its list of installed apps, as it is now.
    /// `pictures` are those of its programs, in their order, each as an icon file has it.
    fn show_app(&self, app: &App, pictures: &[Option<Vec<u8>>]) -> Result<(), String>;
    /// Removes what the host shows of the app and keeps of it, and last what was written down.
    fn remove(&self, id: &Id) -> Result<(), String>;
}

/// What is done in the guest, by the program that DSW has there. It knows an app by the id it was given
/// here.
pub trait Guest {
    /// Returns once the guest runs, which it is started for, or says why it does not. Nothing is asked of
    /// one that does not.
    fn ready(&self) -> Result<(), String>;
    /// Copies the host's file `file` to where the guest's user finds what was downloaded, for the app
    /// `id`, and says what program it is there.
    fn bring(&self, id: &Id, file: &Path) -> Result<Program, String>;
    /// Opens a program or a package as the guest's desktop does, until it and all it started are gone.
    /// What its processes may use of the host is what `run` says, from the first one on. When it ended and
    /// programs it started go on, `goes_on` is asked with how it ended, and again each time one more of
    /// them is gone, until it says that nothing more is waited for.
    fn run(&self, run: Run, goes_on: &mut dyn FnMut(&Ended) -> bool) -> Result<Ended, String>;
    /// The programs the app put into the guest's menu of programs and on its desktop.
    fn programs(&self, id: &Id) -> Result<Vec<Program>, String>;
    /// The picture of a program, as an icon file has it. `None` for one without any.
    fn picture(&self, program: &Program) -> Result<Option<Vec<u8>>, String>;
    /// Ends the app's programs and has the guest remove the app.
    fn remove(&self, id: &Id) -> Result<(), String>;
}

/// The apps of the guest `guest`, as `host` shows them.
pub struct Sandbox<H, G> {
    pub host: H,
    pub guest: G,
}

impl<H: Host, G: Guest> Sandbox<H, G> {
    /// Every installed app.
    pub fn list(&self) -> Result<Vec<App>, String> {
        let records = self.host.records()?;
        let mut apps: Vec<App> = records.iter().filter_map(|text| App::read(text)).collect();
        apps.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(apps)
    }

    pub fn find(&self, id: &str) -> Result<App, String> {
        let id = self.existing(id)?;
        let text = self.host.record(&id)?.unwrap_or_default();
        App::read(&text).ok_or_else(|| {
            format!("what was written down of {id} cannot be read: remove it and install it again")
        })
    }

    fn existing(&self, id: &str) -> Result<Id, String> {
        let unknown = || format!("no app {id} is installed: `dsw list` shows them");
        let found = Id::new(id).ok_or_else(unknown)?;
        match self.host.record(&found)? {
            Some(_) => Ok(found),
            None => Err(unknown()),
        }
    }

    /// Runs the installer `file` in the guest. When the app cannot be installed, nothing of it stays on
    /// the host.
    ///
    /// Installers like to start what they installed. `installed` is told of the app as soon as it is
    /// there, and this returns when the last program is gone.
    pub fn install(
        &self,
        file: &Path,
        with: With,
        permissions: Permissions,
        mut installed: impl FnMut(&App),
    ) -> Result<App, String> {
        let name = file
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{} is not a file", file.display()))?;
        let mut app = App {
            id: Id::of_name(&name, |id| !matches!(self.host.record(id), Ok(None))),
            name,
            programs: Vec::new(),
            permissions,
        };
        self.guest.ready()?;
        // Written down first: an installation that is cut off can then be found and removed.
        if !self.host.claim(&app.id, &app.json().to_string())? {
            return Err(format!("{} is being installed already", app.id));
        }
        match self.fill(&mut app, file, with, &mut installed) {
            Ok(()) => Ok(app),
            Err(why) => match self.take_out(&app.id) {
                Ok(()) => Err(why),
                Err(left) => Err(format!("{why}; and what it left was not removed: {left}")),
            },
        }
    }

    /// Out of the guest first: as long as something is there, the user finds it here.
    fn take_out(&self, id: &Id) -> Result<(), String> {
        self.guest.remove(id)?;
        self.host.remove(id)
    }

    fn fill(
        &self,
        app: &mut App,
        file: &Path,
        with: With,
        installed: &mut dyn FnMut(&App),
    ) -> Result<(), String> {
        let mut permissions = app.permissions.clone();
        let brought = match with {
            With::Nothing => self.guest.bring(&app.id, file)?,
            With::ItsFolder => {
                let (folder, installer) = in_its_folder(file)?;
                permissions.open(&folder, false, &self.host.system_folders()?)?;
                installer
            }
        };
        let id = app.id.clone();
        let mut is_there = false;
        let run = Run {
            id: &id,
            program: &brought,
            permissions: &permissions,
            installs: true,
        };
        // One that only starts the real installer has put nothing into the start menu yet.
        let ended = self.guest.run(run, &mut |ended| {
            let programs = match self.guest.programs(&id) {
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
            if let Some(now) = self.look_again(&app.id)? {
                *app = now;
            }
            return Ok(());
        }
        app.take(self.guest.programs(&app.id)?);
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
            if is_program(&brought.path) {
                app.take(vec![brought]);
                // It goes on needing what is beside it.
                app.permissions = permissions;
            }
        }
        self.keep(app)
    }

    /// Writes `app` down as it is now, and has the host show it.
    fn keep(&self, app: &App) -> Result<(), String> {
        self.host.keep(&app.id, &app.json().to_string())?;
        // An app without its picture is shown all the same.
        let pictures: Vec<_> = (app.programs.iter())
            .map(|program| self.guest.picture(program).unwrap_or_default())
            .collect();
        self.host.show_app(app, &pictures)
    }

    /// Has the host show the programs that are in the app's start menu now: it may have brought
    /// itself up to date. `None` when the app was removed in the meantime.
    fn look_again(&self, id: &Id) -> Result<Option<App>, String> {
        let Ok(mut app) = self.find(id.as_str()) else {
            return Ok(None);
        };
        let programs = self.guest.programs(id)?;
        if !programs.is_empty() && programs != app.programs {
            app.take(programs);
            self.keep(&app)?;
        }
        Ok(Some(app))
    }

    /// Runs the program of the app `id` that is called `program`, or is at that path as the app
    /// sees it. Without a name it is the only one the app has.
    pub fn run(&self, id: &str, program: Option<&str>) -> Result<u32, String> {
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
        self.guest.ready()?;
        let run = Run {
            id: &app.id,
            program,
            permissions: &app.permissions,
            installs: false,
        };
        let ended = self.guest.run(run, &mut |_| true)?;
        self.look_again(&app.id)?;
        Ok(ended.code)
    }

    /// Removes the app `id`. Nothing of it is left on the host.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        self.take_out(&self.existing(id)?)
    }

    /// Changes what the app `id` may use, from its next start on.
    pub fn permit(
        &self,
        id: &str,
        change: impl FnOnce(&mut Permissions, &[String]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut app = self.find(id)?;
        change(&mut app.permissions, &self.host.system_folders()?)?;
        self.host.keep(&app.id, &app.json().to_string())
    }
}

/// Whether the file at `path` is a program itself, and no package that another one reads.
fn is_program(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ending)| same(ending, "exe"))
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
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use dsx_base::allowed::Use;

    use super::*;

    /// What a host keeps and shows.
    #[derive(Default)]
    struct Desktop {
        records: RefCell<BTreeMap<String, String>>,
        /// The names in its menu of programs, and how many have a picture.
        entries: RefCell<BTreeMap<String, (Vec<String>, usize)>>,
    }

    /// A guest that has what a test gives it.
    #[derive(Default)]
    struct Inside {
        is_off: bool,
        /// The apps that something of is in the guest.
        has: RefCell<Vec<Id>>,
        /// How each run ends, and what the installer leaves in the menu.
        ends: Ended,
        installs: Vec<Program>,
        /// The menu each time a program of the run is gone while others go on.
        goes_on: Vec<Vec<Program>>,
        now: RefCell<Option<Vec<Program>>>,
        ran: RefCell<Vec<(String, bool, Permissions)>>,
    }

    impl Host for Desktop {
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
        fn system_folders(&self) -> Result<Vec<String>, String> {
            Ok(vec![r"C:\Windows".into()])
        }
        fn show_app(&self, app: &App, pictures: &[Option<Vec<u8>>]) -> Result<(), String> {
            assert_eq!(pictures.len(), app.programs.len());
            let names = app.programs.iter().map(|program| program.name.clone());
            let shown = (names.collect(), pictures.iter().flatten().count());
            self.entries.borrow_mut().insert(app.id.to_string(), shown);
            Ok(())
        }
        fn remove(&self, id: &Id) -> Result<(), String> {
            self.records.borrow_mut().remove(id.as_str());
            self.entries.borrow_mut().remove(id.as_str());
            Ok(())
        }
    }

    impl Guest for Inside {
        fn ready(&self) -> Result<(), String> {
            match self.is_off {
                true => Err("it does not run".into()),
                false => Ok(()),
            }
        }
        fn bring(&self, id: &Id, file: &Path) -> Result<Program, String> {
            self.has.borrow_mut().push(id.clone());
            let name = file.file_name().unwrap().to_string_lossy();
            Ok(Program {
                name: file.file_stem().unwrap().to_string_lossy().into_owned(),
                path: format!(r"C:\Users\Me\Downloads\{name}"),
                ..Program::default()
            })
        }
        fn run(&self, run: Run, goes_on: &mut dyn FnMut(&Ended) -> bool) -> Result<Ended, String> {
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
        fn programs(&self, _: &Id) -> Result<Vec<Program>, String> {
            let now = self.now.borrow().clone();
            Ok(now.unwrap_or(self.installs.clone()))
        }
        fn picture(&self, program: &Program) -> Result<Option<Vec<u8>>, String> {
            match &*program.name {
                "Tool" => Err("it has gone".into()),
                _ => Ok(Some(vec![1])),
            }
        }
        fn remove(&self, id: &Id) -> Result<(), String> {
            self.has.borrow_mut().retain(|has| has != id);
            Ok(())
        }
    }

    fn sandbox(guest: Inside) -> Sandbox<Desktop, Inside> {
        Sandbox {
            host: Desktop::default(),
            guest,
        }
    }

    fn program(name: &str) -> Program {
        Program {
            name: name.into(),
            path: format!(r"C:\Program Files\App\{name}.exe"),
            ..Program::default()
        }
    }

    fn installed(sandbox: &Sandbox<Desktop, Inside>, file: &str) -> Result<App, String> {
        let permissions = Permissions::default();
        sandbox.install(Path::new(file), With::Nothing, permissions, |_| {})
    }

    fn is_empty(sandbox: &Sandbox<Desktop, Inside>) -> bool {
        sandbox.host.records.borrow().is_empty()
            && sandbox.host.entries.borrow().is_empty()
            && sandbox.guest.has.borrow().is_empty()
    }

    #[test]
    fn x_fr34_an_installed_app_runs_with_what_it_is_allowed_and_leaves_nothing() {
        let sandbox = sandbox(Inside {
            installs: vec![program("App")],
            ..Inside::default()
        });
        let app = installed(&sandbox, "App Setup.exe").unwrap();
        assert_eq!((app.id.as_str(), &*app.name), ("app-setup", "App"));
        assert_eq!(sandbox.list().unwrap(), std::slice::from_ref(&app));
        sandbox
            .permit("app-setup", |may, kept| {
                may.set("network", true);
                may.open(r"D:\Work", true, kept)
            })
            .unwrap();
        assert_eq!(sandbox.run("app-setup", None), Ok(0));
        assert_eq!(sandbox.run("app-setup", Some("app")), Ok(0));
        let ran = sandbox.guest.ran.take();
        assert_eq!(ran[0].0, r"C:\Users\Me\Downloads\App Setup.exe");
        assert!(ran[0].1 && ran[0].2 == Permissions::default());
        assert_eq!(ran[1].0, r"C:\Program Files\App\App.exe");
        assert!(!ran[1].1);
        assert_eq!(ran[1].2.folders, [(r"D:\Work".to_owned(), true)]);
        assert!(ran[1].2.grants.has(Use::Network) && !ran[1].2.grants.has(Use::Camera));
        sandbox.remove("app-setup").unwrap();
        assert!(is_empty(&sandbox));
        assert!(sandbox.run("app-setup", None).is_err());
        assert!(sandbox.remove("app-setup").is_err());
    }

    #[test]
    fn x_fr34_an_app_is_installed_when_its_installer_ended_though_it_goes_on() {
        // A program that starts the real installer and ends, the installer, and then the app.
        let sandbox = sandbox(Inside {
            goes_on: vec![vec![], vec![program("App")]],
            installs: vec![program("App"), program("Tool")],
            ..Inside::default()
        });
        let mut told = Vec::new();
        let file = Path::new("App Setup.exe");
        let app = sandbox.install(file, With::Nothing, Permissions::default(), |app| {
            assert_eq!(sandbox.list().unwrap(), std::slice::from_ref(app));
            told.push(app.programs.len());
        });
        assert_eq!(told, [1]);
        // What came later is there as well.
        let app = app.unwrap();
        assert_eq!(app.programs.len(), 2);
        assert_eq!(sandbox.list().unwrap(), [app]);
    }

    #[test]
    fn x_fr34_the_host_shows_the_programs_the_app_has_now() {
        let before = sandbox(Inside {
            installs: vec![program("App")],
            ..Inside::default()
        });
        installed(&before, "App Setup.exe").unwrap();
        let shown = |it: &Sandbox<Desktop, Inside>| it.host.entries.borrow()["app-setup"].clone();
        assert_eq!(shown(&before), (vec!["App".to_owned()], 1));
        // It brings itself up to date while it runs. The new one has no picture, and is shown.
        let after = Sandbox {
            host: before.host,
            guest: Inside {
                installs: vec![program("App"), program("Tool")],
                ..Inside::default()
            },
        };
        after.run("app-setup", None).unwrap();
        let names = ["App", "Tool"].map(str::to_owned).to_vec();
        assert_eq!(shown(&after), (names, 1));
        assert_eq!(after.find("app-setup").unwrap().programs.len(), 2);
    }

    #[test]
    fn x_fr34_an_app_removed_while_it_goes_on_stays_removed() {
        let sandbox = sandbox(Inside {
            goes_on: vec![vec![program("App")]],
            ..Inside::default()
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
    fn x_fr34_an_installer_that_fails_leaves_nothing() {
        let sandbox = sandbox(Inside {
            ends: Ended { code: 5 },
            ..Inside::default()
        });
        let why = installed(&sandbox, "App Setup.exe").unwrap_err();
        assert!(why.contains("ended with 5"));
        assert!(is_empty(&sandbox));
    }

    #[test]
    fn x_fr34_nothing_is_written_down_of_an_app_while_the_guest_does_not_run() {
        let sandbox = sandbox(Inside {
            is_off: true,
            ..Inside::default()
        });
        let why = installed(&sandbox, "App Setup.exe").unwrap_err();
        assert_eq!(why, "it does not run");
        assert!(is_empty(&sandbox) && sandbox.guest.ran.borrow().is_empty());
    }

    #[test]
    fn x_fr34_a_program_that_needs_no_installation_is_the_app() {
        let sandbox = sandbox(Inside::default());
        let app = installed(&sandbox, "App Setup.exe").unwrap();
        assert_eq!(app.programs.len(), 1);
        assert_eq!(app.programs[0].path, r"C:\Users\Me\Downloads\App Setup.exe");
        assert_eq!(sandbox.run("app-setup", None), Ok(0));
    }

    #[test]
    fn x_fr34_a_package_is_no_program() {
        for installs in [vec![program("App")], vec![]] {
            let sandbox = sandbox(Inside {
                installs: installs.clone(),
                ..Inside::default()
            });
            let app = installed(&sandbox, "Package.msi").unwrap();
            let opened = sandbox.guest.ran.borrow()[0].0.clone();
            assert_eq!(opened, r"C:\Users\Me\Downloads\Package.msi");
            assert_eq!(app.programs, installs);
            // One that shows no program has them all the same.
            assert_eq!(sandbox.run("package", None).is_ok(), !installs.is_empty());
            let by_path = sandbox.run("package", Some(r"C:\Tools\tool.exe"));
            assert_eq!(by_path, Ok(0));
        }
    }

    #[test]
    fn x_fr34_an_installer_of_several_files_reads_its_folder_while_it_installs() {
        let folder = std::path::absolute("disk").unwrap();
        let file = folder.join("App Setup.exe");
        let folder = folder.to_string_lossy().into_owned();
        // What installs nothing is a program that needs the files beside it from then on.
        for (installs, stays_open) in [(vec![program("App")], false), (vec![], true)] {
            let sandbox = sandbox(Inside {
                installs,
                ..Inside::default()
            });
            let app = sandbox.install(&file, With::ItsFolder, Permissions::default(), |_| {});
            if !cfg!(windows) {
                // The folder has no drive there.
                assert!(app.is_err());
                continue;
            }
            let app = app.unwrap();
            let open = [(folder.clone(), false)];
            let ran = sandbox.guest.ran.take();
            assert_eq!(ran[0].0, file.to_string_lossy());
            assert_eq!(ran[0].2.folders, open);
            assert_eq!(app.permissions.folders == open, stays_open);
            assert_eq!(app.permissions.folders.is_empty(), !stays_open);
        }
    }

    #[test]
    fn x_fr34_of_several_programs_the_user_says_which() {
        let sandbox = sandbox(Inside {
            installs: vec![program("One"), program("Two")],
            ..Inside::default()
        });
        installed(&sandbox, "App Setup.exe").unwrap();
        assert!(sandbox
            .run("app-setup", None)
            .unwrap_err()
            .contains("One, Two"));
        assert!(sandbox.run("app-setup", Some("Three")).is_err());
        assert!(sandbox.run("app-setup", Some("two")).is_ok());
        assert!(sandbox
            .run("app-setup", Some(r"C:\Tools\three.exe"))
            .is_ok());
        assert_eq!(sandbox.guest.ran.borrow()[2].0, r"C:\Tools\three.exe");
    }
}
