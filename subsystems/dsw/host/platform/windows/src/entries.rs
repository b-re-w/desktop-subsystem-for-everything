//! What the host shows of an installed app: an entry in the user's start menu for each program, and
//! one in the list of installed apps, which removes it. Each names the app as one of the sandbox.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use dsw_host_core::app::{App, Id, Program};
use dsw_host_core::shown::window_id;
use dsx_base::background_process::command_line;
use dsx_base::com_apartment::ComApartment;
use dsx_base::sandbox::app_name;
use dsx_window::shell_link::{self, Shortcut};

use crate::installing::OPENER;
use crate::keys;
use crate::records::Records;
use crate::shown_before::{self, Known};

/// Where the host lists the apps this user installed.
const INSTALLED: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

pub struct Entries<'a> {
    /// The folder of the user's start menu.
    pub menu: &'a Path,
    /// The folder of DSW's programs.
    pub programs: &'a Path,
    /// What the host tells the app from others by.
    pub app: String,
    /// What is kept of the apps, their pictures among it.
    pub records: &'a Records,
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
    pub fn show(&self, app: &App) -> Result<(), String> {
        let _com = ComApartment::enter();
        fs::create_dir_all(self.menu)
            .map_err(|why| format!("making {}: {why}", self.menu.display()))?;
        let opener = self.opener();
        let before = self.in_menu()?;
        let mut now: Vec<PathBuf> = Vec::new();
        for (number, program) in app.programs.iter().enumerate() {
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
                    icon: self.picture(app, number),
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
        self.list(app)
    }

    /// The picture of the app's program `number`, or DSW's own for one that has none.
    fn picture(&self, app: &App, number: usize) -> (PathBuf, i32) {
        let own = self.records.picture(&app.id, number);
        (if own.is_file() { own } else { self.opener() }, 0)
    }

    /// Lists the app among the installed ones.
    fn list(&self, app: &App) -> Result<(), String> {
        let opener = self.opener();
        let remove = ["remove", app.id.as_str()].map(str::to_owned);
        let remove = command_line(&opener.to_string_lossy(), &remove);
        let (picture, index) = self.picture(app, 0);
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

    /// Removes the app's entries, and what the desktop kept of them. `folder` is the one of what is kept
    /// of the app.
    pub fn remove(&self, folder: &Path) -> Result<(), String> {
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
            folder: &folder.to_string_lossy(),
        })?;
        keys::remove(&self.key())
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

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_host_core::app::Permissions;

    #[test]
    fn x_fr34_the_host_shows_an_app_as_one_of_the_sandbox_and_nothing_of_it_once_it_is_removed() {
        let name = format!("DSW-Test-{}.entries", std::process::id());
        let top = std::env::temp_dir().join(&name);
        let records = Records(top.join("apps"));
        let id = Id::new("notes").unwrap();
        let entries = Entries {
            menu: &top.join("menu"),
            programs: &top.join("programs"),
            app: name_of(&name, &id),
            records: &records,
        };
        let program = |name: &str| Program {
            name: name.into(),
            path: format!(r"C:\Program Files\Notes\{name}.exe"),
            ..Program::default()
        };
        let mut app = App {
            id: id.clone(),
            name: "Notes".into(),
            programs: vec![program("Notes"), program("Tool")],
            permissions: Permissions::default(),
        };
        records.claim(&id, "record").unwrap();
        records.keep_pictures(&id, &[Some(vec![1]), None]).unwrap();
        entries.show(&app).unwrap();
        let names = |entries: &Entries| {
            let mut names: Vec<_> = (entries.in_menu().unwrap().iter())
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let shown = {
            let _com = ComApartment::enter();
            assert_eq!(
                names(&entries),
                ["Notes (Sandbox).lnk", "Tool (Sandbox).lnk"]
            );
            shell_link::read(&entries.menu.join("Notes (Sandbox).lnk")).unwrap()
        };
        assert_eq!(shown.arguments, "run notes Notes");
        assert_eq!(shown.target, entries.programs.join(OPENER));
        assert_eq!(shown.app_user_model_id, format!("{name}.notes.Notes"));
        assert_eq!(shown.icon.0, records.picture(&id, 0));
        let has = |value: &str| {
            let values = keys::values(&entries.key()).unwrap();
            values.iter().any(|one| one == value)
        };
        assert!(has("DisplayName") && has("UninstallString") && has("NoModify"));

        // The app has fewer programs now.
        app.programs.pop();
        entries.show(&app).unwrap();
        {
            let _com = ComApartment::enter();
            assert_eq!(names(&entries), ["Notes (Sandbox).lnk"]);
        }
        entries.remove(&records.folder(&id)).unwrap();
        records.forget(&id).unwrap();
        assert!(!has("DisplayName") && !entries.menu.join("Notes (Sandbox).lnk").exists());
        fs::remove_dir_all(top).unwrap();
    }
}
