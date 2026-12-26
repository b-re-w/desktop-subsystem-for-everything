//! An installed app, as the sandbox keeps it.

use dsw_view::paths::{below, same};
use serde_json::{json, Value};

/// What an app is called in commands and in the names of its folder and key: small letters,
/// digits and hyphens.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Id(String);

/// The host allows 64 characters for the name of a container, and ours begins with `dsw.`.
const LONGEST: usize = 40;

impl Id {
    pub fn new(text: &str) -> Option<Id> {
        let fits = !text.is_empty()
            && text.len() <= LONGEST
            && text
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
        fits.then(|| Id(text.to_owned()))
    }

    /// The one for an app called `name`, with a number when `taken` knows it already.
    pub fn of_name(name: &str, mut taken: impl FnMut(&Id) -> bool) -> Id {
        let mut text = String::new();
        for letter in name.chars() {
            if letter.is_ascii_alphanumeric() {
                text.push(letter.to_ascii_lowercase());
            } else if !text.is_empty() && !text.ends_with('-') {
                text.push('-');
            }
        }
        // Room for a number after it.
        text.truncate(LONGEST - 6);
        let text = match text.trim_end_matches('-') {
            "" => "app",
            text => text,
        };
        let first = Id(text.to_owned());
        if !taken(&first) {
            return first;
        }
        (2u32..)
            .map(|number| Id(format!("{text}-{number}")))
            .find(|id| !taken(id))
            .unwrap_or(first)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.0)
    }
}

/// What an app may use of the host. Nothing, unless the user allows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions {
    pub network: bool,
    pub camera: bool,
    pub microphone: bool,
    pub usb: bool,
    /// The folders that are open to it, and whether it may write there.
    pub folders: Vec<(String, bool)>,
}

impl Permissions {
    /// Allows or refuses the thing called `name`; `false` when there is none of that name.
    pub fn set(&mut self, name: &str, on: bool) -> bool {
        let what = match name {
            "network" => &mut self.network,
            "camera" => &mut self.camera,
            "microphone" => &mut self.microphone,
            "usb" => &mut self.usb,
            _ => return false,
        };
        *what = on;
        true
    }

    /// Opens `folder` to the app, to write in or only to read. The folders in `kept` are the
    /// system's and the programs': an app that installs there does so in files of its own, and with
    /// the host's folder open it would do so on the host.
    pub fn open(&mut self, folder: &str, writes: bool, kept: &[String]) -> Result<(), String> {
        let folder = folder.trim_end_matches(['\\', '/']).replace('/', r"\");
        let mut letters = folder.chars();
        let on_a_drive = letters
            .next()
            .is_some_and(|drive| drive.is_ascii_alphabetic())
            && letters.next() == Some(':')
            && !folder.split('\\').any(|name| name == "." || name == "..");
        if !on_a_drive {
            return Err(format!(
                "{folder} is not the whole path of a folder on a drive"
            ));
        }
        for kept in kept {
            if below(&folder, kept).is_some() || below(kept, &folder).is_some() {
                return Err(format!(
                    "{folder} cannot be opened to an app, since what apps install belongs in \
                     {kept}: open a folder of your own files"
                ));
            }
        }
        self.close(&folder);
        self.folders.push((folder, writes));
        Ok(())
    }

    /// Closes `folder` again. `false` when it was not open.
    pub fn close(&mut self, folder: &str) -> bool {
        let folder = folder.trim_end_matches(['\\', '/']).replace('/', r"\");
        let before = self.folders.len();
        self.folders.retain(|(open, _)| !same(open, &folder));
        self.folders.len() != before
    }
}

/// A program of an app that the user starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    /// Its path as the app sees it.
    pub path: String,
    pub arguments: String,
    /// The folder it starts in, as the app sees it. Empty for the program's own.
    pub folder: String,
    /// The file with its picture, as the app sees it, and the picture's number in it. An empty path
    /// for the program itself.
    pub icon: (String, i32),
    /// What the app itself has the taskbar know its windows by; empty when it says nothing.
    pub window_id: String,
}

/// An installed app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub id: Id,
    pub name: String,
    pub programs: Vec<Program>,
    pub permissions: Permissions,
}

impl App {
    /// Takes `programs` for those the user starts. An app with one of them is called as it is.
    pub fn take(&mut self, programs: Vec<Program>) {
        if let [only] = programs.as_slice() {
            self.name = only.name.clone();
        }
        self.programs = programs;
    }

    pub fn json(&self) -> Value {
        let programs: Vec<Value> = self
            .programs
            .iter()
            .map(|program| {
                json!({
                    "name": program.name,
                    "path": program.path,
                    "arguments": program.arguments,
                    "folder": program.folder,
                    "icon": program.icon.0,
                    "icon_number": program.icon.1,
                    "window_id": program.window_id,
                })
            })
            .collect();
        let folders: Vec<Value> = self
            .permissions
            .folders
            .iter()
            .map(|(path, writes)| json!({ "path": path, "writes": writes }))
            .collect();
        json!({
            "id": self.id.as_str(),
            "name": self.name,
            "programs": programs,
            "network": self.permissions.network,
            "camera": self.permissions.camera,
            "microphone": self.permissions.microphone,
            "usb": self.permissions.usb,
            "folders": folders,
        })
    }

    /// The app `text` describes; `None` when it is no such text.
    pub fn read(text: &str) -> Option<App> {
        let value: Value = serde_json::from_str(text).ok()?;
        let word = |value: &Value, name: &str| Some(value.get(name)?.as_str()?.to_owned());
        let allowed = |name: &str| value.get(name)?.as_bool();
        let programs = value.get("programs")?.as_array()?.iter().map(|program| {
            Some(Program {
                name: word(program, "name")?,
                path: word(program, "path")?,
                arguments: word(program, "arguments")?,
                folder: word(program, "folder")?,
                icon: (
                    word(program, "icon")?,
                    i32::try_from(program.get("icon_number")?.as_i64()?).ok()?,
                ),
                window_id: word(program, "window_id")?,
            })
        });
        let folders = value
            .get("folders")?
            .as_array()?
            .iter()
            .map(|folder| Some((word(folder, "path")?, folder.get("writes")?.as_bool()?)));
        Some(App {
            id: Id::new(value.get("id")?.as_str()?)?,
            name: word(&value, "name")?,
            programs: programs.collect::<Option<_>>()?,
            permissions: Permissions {
                network: allowed("network")?,
                camera: allowed("camera")?,
                microphone: allowed("microphone")?,
                usb: allowed("usb")?,
                folders: folders.collect::<Option<_>>()?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_an_app_is_kept_as_it_was_written_down() {
        let app = App {
            id: Id::new("notes-2").unwrap(),
            name: "메모 \"Notes\"".into(),
            programs: vec![Program {
                name: "Notes".into(),
                path: r"C:\Program Files\Notes\notes.exe".into(),
                arguments: "--new".into(),
                folder: String::new(),
                icon: (r"C:\App\app.ico".into(), 2),
                window_id: "Company.App".into(),
            }],
            permissions: Permissions {
                network: true,
                folders: vec![(r"D:\Notes".into(), true)],
                ..Permissions::default()
            },
        };
        assert_eq!(App::read(&app.json().to_string()), Some(app));
        assert_eq!(App::read("{}"), None);
        assert_eq!(App::read("not json"), None);
    }

    #[test]
    fn w_fr11_an_app_may_use_nothing_until_the_user_allows_it() {
        let mut may = Permissions::default();
        assert!(!may.network && !may.camera && !may.microphone && !may.usb);
        assert!(may.folders.is_empty());
        for name in ["network", "camera", "microphone", "usb"] {
            assert!(may.set(name, true), "{name}");
        }
        assert!(may.network && may.camera && may.microphone && may.usb);
        assert!(!may.set("everything", true));
    }

    #[test]
    fn w_fr11_a_folder_apps_install_to_is_never_opened() {
        let kept = [r"C:\Windows".to_owned(), r"C:\Program Files".to_owned()];
        let mut may = Permissions::default();
        for folder in [
            r"C:\",
            r"c:\windows\Temp",
            "C:/Program Files",
            "Documents",
            r"D:\a\..\b",
        ] {
            assert!(may.open(folder, false, &kept).is_err(), "{folder}");
        }
        may.open("D:/Photos/", false, &kept).unwrap();
        // Opened again for writing, it is there once.
        may.open(r"d:\photos", true, &kept).unwrap();
        assert_eq!(may.folders, [(r"d:\photos".to_owned(), true)]);
        assert!(may.close(r"D:\Photos\"));
        assert!(!may.close(r"D:\Photos"));
    }

    #[test]
    fn w_fr11_each_app_has_an_id_of_its_own() {
        assert_eq!(
            Id::of_name("Notepad++ 8.6 (x64)", |_| false).as_str(),
            "notepad-8-6-x64"
        );
        assert_eq!(Id::of_name("메모장", |_| false).as_str(), "app");
        let taken = ["app", "app-2"];
        let id = Id::of_name("App", |id| taken.contains(&id.as_str()));
        assert_eq!(id.as_str(), "app-3");
        let long = Id::of_name(&"long name ".repeat(9), |id| {
            !id.as_str().ends_with("-9999")
        });
        assert!(Id::new(long.as_str()).is_some());
        for text in ["", "A", "a/b", "..", &"a".repeat(41)] {
            assert_eq!(Id::new(text), None);
        }
    }
}
