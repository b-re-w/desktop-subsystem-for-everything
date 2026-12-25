//! What the host shows of an installed app: an entry in the user's start menu for each program, and
//! one in the list of installed apps, which removes it. Each names the app as one of the sandbox.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use dsw_host_core::app::{App, Id, Program};
use dsw_view::files::Place;
use dsw_view::shown::window_id;
use dsw_view::told::Told;
use dsx_base::background_process::command_line;
use dsx_base::com_apartment::ComApartment;
use dsx_base::sandbox::app_name;
use dsx_window::shell_link::{self, Shortcut};

use crate::installing::OPENER;
use crate::keys;
use crate::shown_before::{self, Known};

/// Where the host lists the apps this user installed.
const INSTALLED: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

pub struct Entries<'a> {
    /// The folder of the user's start menu.
    pub menu: &'a Path,
    /// The folder of the sandbox's programs.
    pub programs: &'a Path,
    /// What the host tells the app from others by.
    pub app: String,
}

/// The identifier of the windows and the entry of `program`.
pub fn id_of(app: &str, program: &Program) -> String {
    let own = if program.window_id.is_empty() {
        &program.name
    } else {
        &program.window_id
    };
    window_id(app, own)
}

/// Where the host finds the picture of `program`. An app may name any file there, and the desktop
/// would open it, so it is one the app itself can read.
fn icon(told: &Told, program: &Program) -> Option<(PathBuf, i32)> {
    let (path, index) = &program.icon;
    [(path, *index), (&program.path, 0)]
        .into_iter()
        .find_map(|(path, index)| {
            let own = match told.file(path, false) {
                Place::Own(own) => own,
                Place::System(own) if Path::new(&own).is_file() => own,
                Place::System(_) | Place::Offered => path.clone(),
                Place::Host => return None,
            };
            let own = PathBuf::from(own);
            own.is_file().then_some((own, index))
        })
}

impl Entries<'_> {
    fn opener(&self) -> PathBuf {
        self.programs.join(OPENER)
    }

    /// The app's own entries in the start menu.
    fn in_menu(&self) -> Result<Vec<PathBuf>, String> {
        let entries = match fs::read_dir(self.menu) {
            Ok(entries) => entries,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(why) => return Err(format!("reading {}: {why}", self.menu.display())),
        };
        let first = window_id(&self.app, "");
        Ok(entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension() == Some(OsStr::new("lnk")))
            .filter(|path| {
                shell_link::read(path).is_ok_and(|link| link.app_user_model_id.starts_with(&first))
            })
            .collect())
    }

    /// Shows `app` as it is now.
    pub fn show(&self, app: &App, told: &Told) -> Result<(), String> {
        let _com = ComApartment::enter();
        fs::create_dir_all(self.menu)
            .map_err(|why| format!("making {}: {why}", self.menu.display()))?;
        let opener = self.opener();
        let before = self.in_menu()?;
        let mut now: Vec<PathBuf> = Vec::new();
        for program in &app.programs {
            // Another app may have a program of this name.
            let path = (1..)
                .map(|number| {
                    let name = match number {
                        1 => program.name.clone(),
                        _ => format!("{} {number}", program.name),
                    };
                    self.menu.join(format!("{}.lnk", app_name(&name, true)))
                })
                .find(|path| !now.contains(path) && (before.contains(path) || !path.exists()))
                .unwrap_or_default();
            let arguments = ["run", app.id.as_str(), &program.name].map(str::to_owned);
            shell_link::write(
                &path,
                &Shortcut {
                    target: opener.clone(),
                    arguments: arguments_of(&arguments),
                    icon: icon(told, program).unwrap_or((opener.clone(), 0)),
                    working_dir: self.programs.to_owned(),
                    description: String::new(),
                    app_user_model_id: id_of(&self.app, program),
                },
            )?;
            now.push(path);
        }
        for old in before.iter().filter(|path| !now.contains(path)) {
            remove_file(old)?;
        }
        self.list(app, told)
    }

    /// Lists the app among the installed ones.
    fn list(&self, app: &App, told: &Told) -> Result<(), String> {
        let opener = self.opener();
        let remove = ["remove", app.id.as_str()].map(str::to_owned);
        let remove = command_line(&opener.to_string_lossy(), &remove);
        let picture = app.programs.first().and_then(|first| icon(told, first));
        let (picture, index) = picture.unwrap_or((opener, 0));
        keys::write(
            &self.key(),
            &[
                ("DisplayName", &app_name(&app.name, true)),
                ("DisplayIcon", &format!("{},{index}", picture.display())),
                ("UninstallString", &remove),
                ("QuietUninstallString", &remove),
            ],
            // There is nothing to change or to repair, so the list offers neither.
            &[("NoModify", 1), ("NoRepair", 1)],
        )
    }

    fn key(&self) -> String {
        format!(r"{INSTALLED}\{}", self.app)
    }

    /// Removes the app's entries, and what the desktop kept of them. `folder` is the one of its
    /// container.
    pub fn remove(&self, folder: Option<&Path>) -> Result<(), String> {
        let _com = ComApartment::enter();
        let entries = self.in_menu()?;
        for path in &entries {
            if let Ok(entry) = shell_link::read(path) {
                shown_before::forget_files(&entry.app_user_model_id);
            }
            remove_file(path)?;
        }
        let names = entries.iter().filter_map(|path| path.file_name());
        let names: Vec<String> = names
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        shown_before::forget(&Known {
            first: &window_id(&self.app, ""),
            entries: &names,
            folder: folder.map(Path::to_string_lossy).as_deref(),
        })?;
        keys::remove_one(&self.key())
    }
}

/// What the host tells the app `id` from others by.
pub fn name_of(name: &str, id: &Id) -> String {
    format!("{name}.{id}")
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(why) if why.kind() != ErrorKind::NotFound => {
            Err(format!("removing {}: {why}", path.display()))
        }
        _ => Ok(()),
    }
}

/// `arguments` as the part of a command line after the program.
fn arguments_of(arguments: &[String]) -> String {
    let line = command_line("x", arguments);
    let program = command_line("x", &[]);
    line[program.len()..].trim_start().to_owned()
}
