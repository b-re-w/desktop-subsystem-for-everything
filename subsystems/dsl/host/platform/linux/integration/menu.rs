//! The guest's apps in a Linux desktop's app menu: a `.desktop` file for each in the user's
//! `applications` folder, and its icon in the user's icon theme. What a Linux desktop reads is
//! what the app's own entry says, so it says the same here, with another command.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use dsl_integration_protocol::Localized;
use dsx_base::desktop_entry::{escape, exec};

use super::{Shell, Shown};
use crate::integration::{icons, say};

pub struct Host {
    applications: PathBuf,
    /// The user's icon theme.
    theme: PathBuf,
}

fn data() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))
}

fn theme() -> Option<PathBuf> {
    Some(data()?.join("icons/hicolor"))
}

/// Where the host's mixer finds the apps' icons.
pub fn sound_icons(_state: &Path) -> Option<PathBuf> {
    theme()
}

/// The mixer finds an app's icon in the theme, by the app's name ([`sound_icons`]).
pub fn mixer_icon(_state: &Path, _package: &str) -> Option<String> {
    None
}

impl Host {
    pub fn new(_state: &Path) -> Result<Host, String> {
        let data = data().ok_or("the user has no home folder")?;
        Ok(Host {
            applications: data.join("applications"),
            theme: data.join("icons/hicolor"),
        })
    }

    /// The entry's file is named after what the desktop knows the app by, so that its windows
    /// are found to be its own; the label is inside.
    fn entry(&self, id: &str) -> PathBuf {
        self.applications.join(format!("{id}.desktop"))
    }

    fn remove_icons(&self, id: &str) {
        for folder in std::fs::read_dir(&self.theme)
            .into_iter()
            .flatten()
            .flatten()
        {
            for ending in ["png", "svg"] {
                let _ = std::fs::remove_file(folder.path().join(format!("apps/{id}.{ending}")));
            }
        }
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    dsx_files::file_write::replace_in_new_folder(path, bytes, "new")
        .map_err(|why| format!("{}: {why}", path.display()))
}

fn texts(key: &str, texts: &[Localized], shown: impl Fn(&str) -> String) -> String {
    let line = |text: &Localized| {
        let key = match text.language.as_str() {
            "" => key.to_owned(),
            language => format!("{key}[{language}]"),
        };
        format!("{key}={}\n", escape(&shown(&text.text)))
    };
    texts.iter().map(line).collect()
}

/// The text of the entry.
fn text(shown: &Shown<'_>, has_icon: bool) -> String {
    let app = shown.app;
    let command = |before: &[&str]| {
        let own = shown.arguments();
        let arguments = before.iter().copied().chain(own.iter().map(String::as_str));
        exec(&shown.opener.to_string_lossy(), arguments)
    };
    let mut text = "[Desktop Entry]\nType=Application\n".to_owned();
    if app.names.iter().any(|name| name.language.is_empty()) {
        text += &texts("Name", &app.names, |name| shown.names.after(name));
    } else {
        text += &format!("Name={}\n", escape(&shown.label));
    }
    text += &texts("Comment", &app.comments, str::to_owned);
    // The files a desktop gives an entry are the host's paths, which the command takes.
    text += &format!("Exec={} %U\n", command(&[]));
    if has_icon {
        text += &format!("Icon={}\n", shown.id);
    }
    text += &format!("StartupWMClass={}\n", shown.id);
    let mut list = |key: &str, items: Vec<String>| {
        if !items.is_empty() {
            let items: String = items
                .iter()
                .map(|item| format!("{};", escape(item).replace(';', "\\;")))
                .collect();
            text += &format!("{key}={items}\n");
        }
    };
    list("Categories", app.categories.clone());
    let schemes = app.url_schemes.iter();
    let types = (app.file_types.iter())
        .map(|file| file.mime.clone())
        .chain(schemes.map(|scheme| format!("x-scheme-handler/{scheme}")));
    list("MimeType", types.collect());
    let plain = |id: &str| {
        !id.is_empty() && (id.bytes()).all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    let actions: Vec<_> = app.actions.iter().filter(|one| plain(&one.id)).collect();
    list(
        "Actions",
        actions.iter().map(|one| one.id.clone()).collect(),
    );
    for action in actions {
        text += &format!("\n[Desktop Action {}]\n", action.id);
        text += &texts("Name", &action.names, str::to_owned);
        text += &format!("Exec={}\n", command(&["--action", &action.id]));
    }
    text
}

impl Shell for Host {
    fn write(&mut self, shown: &Shown<'_>) -> Result<(), String> {
        self.remove_icons(&shown.id);
        let icons = icons::linux(&shown.app.icons);
        for (folder, ending, bytes) in &icons {
            let path = self.theme.join(folder).join("apps");
            write(&path.join(format!("{}.{ending}", shown.id)), bytes)?;
        }
        let text = text(shown, !icons.is_empty());
        write(&self.entry(&shown.id), text.as_bytes())
    }

    fn remove(&mut self, id: &str, _file: &str) -> Result<(), String> {
        self.remove_icons(id);
        match std::fs::remove_file(self.entry(id)) {
            Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(why.to_string()),
            _ => Ok(()),
        }
    }

    fn exists(&self, file: &str) -> bool {
        self.entry(file).is_file()
    }

    /// Nothing else has these names.
    fn is_taken(&self, _file: &str, _id: &str) -> bool {
        false
    }

    fn by_id(&self) -> bool {
        true
    }

    fn changed(&mut self) {
        // Desktops read the theme again when its folder changed.
        if let Ok(folder) = std::fs::File::open(&self.theme) {
            let _ = folder.set_modified(std::time::SystemTime::now());
        }
        // The list of which app opens which type, where the desktop keeps one.
        let updated = Command::new("update-desktop-database")
            .arg(&self.applications)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if let Err(why) = updated {
            if why.kind() != std::io::ErrorKind::NotFound {
                say(&format!("the desktop's list of types is as it was: {why}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::menu::Names;
    use dsl_integration_protocol::{Action, App, FileType};

    fn localized(language: &str, text: &str) -> Localized {
        Localized {
            language: language.into(),
            text: text.into(),
        }
    }

    #[test]
    fn lfr5_the_entry_says_what_the_apps_own_says_with_dsls_command() {
        let app = App {
            id: "org.x.Edit.desktop".into(),
            names: vec![localized("", "Edit"), localized("ko", "편집기")],
            file_types: vec![FileType {
                mime: "text/plain".into(),
                extensions: vec!["txt".into()],
            }],
            url_schemes: vec!["mailto".into()],
            categories: vec!["Utility".into()],
            actions: vec![Action {
                id: "new-window".into(),
                names: vec![localized("", "New Window")],
            }],
            ..App::default()
        };
        let names = Names {
            distribution: None,
            sandbox: true,
        };
        let shown = Shown {
            id: "dsl.ubuntu.org.x.Edit".into(),
            file: "dsl.ubuntu.org.x.Edit".into(),
            distribution: "ubuntu",
            app: &app,
            label: names.after("편집기"),
            comment: String::new(),
            names: &names,
            opener: Path::new("/opt/my dsl/dsl-open"),
            state: None,
        };
        assert_eq!(
            text(&shown, true),
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Edit (Sandbox)\n\
             Name[ko]=편집기 (Sandbox)\n\
             Exec=\"/opt/my dsl/dsl-open\" ubuntu org.x.Edit.desktop %U\n\
             Icon=dsl.ubuntu.org.x.Edit\n\
             StartupWMClass=dsl.ubuntu.org.x.Edit\n\
             Categories=Utility;\n\
             MimeType=text/plain;x-scheme-handler/mailto;\n\
             Actions=new-window;\n\
             \n\
             [Desktop Action new-window]\n\
             Name=New Window\n\
             Exec=\"/opt/my dsl/dsl-open\" --action new-window ubuntu org.x.Edit.desktop\n"
        );
    }

    #[test]
    fn lfr5_an_entry_and_its_icons_go_together() {
        let base = std::env::temp_dir().join(format!("dsl-menu-{}", std::process::id()));
        let mut host = Host {
            applications: base.join("applications"),
            theme: base.join("icons"),
        };
        write(&host.entry("dsl.a.x"), b"x").unwrap();
        let icon = base.join("icons/64x64/apps/dsl.a.x.png");
        write(&icon, b"x").unwrap();
        assert!(host.exists("dsl.a.x"));
        host.remove("dsl.a.x", "dsl.a.x").unwrap();
        assert!(!host.exists("dsl.a.x") && !icon.exists());
        std::fs::remove_dir_all(base).unwrap();
    }
}
