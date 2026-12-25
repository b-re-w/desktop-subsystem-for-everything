//! The guest's apps in Launchpad and Spotlight, which list application bundles: a bundle for
//! each in `~/Applications/DSL Apps`, with its name, its icon and, as its program, a copy of the
//! opener, which reads in the bundle which app it opens. The kinds of files and links the app
//! opens are in the bundle too, so the Finder offers it for them; it is never made the default.

use std::path::{Path, PathBuf};

use dsx_base::app_bundle::{
    identifier_part, plist_string, plist_strings, xml_escape, LOCALIZATIONS,
};

use super::{Shell, Shown};
use crate::integration::icons;

/// The folder of the bundles, in the user's `Applications`.
const FOLDER: &str = "DSL Apps";

/// What every bundle's identifier begins with.
const PREFIX: &str = "org.thisisthepy.dsl.app.";

pub struct Host {
    folder: PathBuf,
}

/// The mixer of macOS shows a playing app by its process, which has its own icon.
pub fn sound_icons(_state: &Path) -> Option<PathBuf> {
    None
}

pub fn mixer_icon(_state: &Path, _package: &str) -> Option<String> {
    None
}

impl Host {
    pub fn new(_state: &Path) -> Result<Host, String> {
        let home = std::env::var_os("HOME").ok_or("the user has no home folder")?;
        Ok(Host {
            folder: PathBuf::from(home).join("Applications").join(FOLDER),
        })
    }

    fn bundle(&self, file: &str) -> PathBuf {
        self.folder.join(format!("{file}.app"))
    }

    fn make(&self, at: &Path, shown: &Shown<'_>) -> std::io::Result<()> {
        let contents = at.join("Contents");
        std::fs::create_dir_all(contents.join("MacOS"))?;
        std::fs::create_dir_all(contents.join("Resources"))?;
        let icon = icons::mac(&shown.app.icons);
        if let Some(icon) = &icon {
            std::fs::write(contents.join("Resources/icon.icns"), icon)?;
        }
        std::fs::write(contents.join("Info.plist"), plist(shown, icon.is_some()))?;
        std::fs::copy(shown.opener, contents.join("MacOS").join(super::OPENER))?;
        Ok(())
    }
}

/// The bundle's `Info.plist`.
fn plist(shown: &Shown<'_>, has_icon: bool) -> String {
    let mut text = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
"#
    .to_owned();
    let mut string = |key: &str, value: &str| {
        let value = xml_escape(value);
        text.push_str(&format!("<key>{key}</key><string>{value}</string>\n"));
    };
    string("CFBundleDevelopmentRegion", "en");
    string("CFBundleExecutable", super::OPENER);
    if has_icon {
        string("CFBundleIconFile", "icon");
    }
    let identifier = format!("{PREFIX}{}", identifier_part(&shown.id));
    string("CFBundleIdentifier", &identifier);
    string("CFBundleInfoDictionaryVersion", "6.0");
    string("CFBundleName", &shown.label);
    string("CFBundleDisplayName", &shown.label);
    string("CFBundlePackageType", "APPL");
    string("CFBundleShortVersionString", "1.0");
    string("LSMinimumSystemVersion", "13.0");
    string("DSLId", &shown.id);
    string("DSLDistribution", shown.distribution);
    string("DSLApp", &shown.app.id);
    let programs = shown.opener.parent().unwrap_or(Path::new("/"));
    string("DSLPrograms", &programs.to_string_lossy());
    if let Some(state) = shown.state {
        string("DSLState", &state.to_string_lossy());
    }
    // The app's own windows are what the Dock shows: the opener only asks for them.
    text.push_str("<key>LSUIElement</key><true/>\n");
    text.push_str(&plist_strings("CFBundleLocalizations", &LOCALIZATIONS));
    let documents: Vec<String> = (shown.app.file_types.iter())
        .filter(|file| !file.extensions.is_empty())
        .map(|file| {
            // An alternate: the user's default for the type stays what it is.
            format!(
                "<dict><key>CFBundleTypeName</key><string>{}</string>\
                 <key>CFBundleTypeRole</key><string>Editor</string>\
                 <key>LSHandlerRank</key><string>Alternate</string>{}{}</dict>",
                xml_escape(&file.mime),
                plist_strings("CFBundleTypeExtensions", &file.extensions),
                plist_strings("CFBundleTypeMIMETypes", &[&file.mime]),
            )
        })
        .collect();
    if !documents.is_empty() {
        text.push_str(&format!(
            "<key>CFBundleDocumentTypes</key><array>{}</array>\n",
            documents.concat()
        ));
    }
    if !shown.app.url_schemes.is_empty() {
        text.push_str(&format!(
            "<key>CFBundleURLTypes</key><array><dict><key>CFBundleURLName</key>\
             <string>{}</string>{}</dict></array>\n",
            xml_escape(&identifier),
            plist_strings("CFBundleURLSchemes", &shown.app.url_schemes)
        ));
    }
    text.push_str("</dict>\n</plist>\n");
    text
}

impl Shell for Host {
    fn write(&mut self, shown: &Shown<'_>) -> Result<(), String> {
        let bundle = self.bundle(&shown.file);
        // Made beside its place, so Launchpad never sees half of one.
        let fresh = self.folder.join(format!(".{}.new", shown.id));
        let _ = std::fs::remove_dir_all(&fresh);
        let made = self.make(&fresh, shown).and_then(|()| {
            match std::fs::remove_dir_all(&bundle) {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => return Err(why),
                _ => {}
            }
            std::fs::rename(&fresh, &bundle)
        });
        made.map_err(|why| {
            let _ = std::fs::remove_dir_all(&fresh);
            format!("{}: {why}", bundle.display())
        })
    }

    fn remove(&mut self, _id: &str, file: &str) -> Result<(), String> {
        match std::fs::remove_dir_all(self.bundle(file)) {
            Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(why.to_string()),
            _ => Ok(()),
        }
    }

    fn exists(&self, file: &str) -> bool {
        self.bundle(file).is_dir()
    }

    fn is_taken(&self, file: &str, id: &str) -> bool {
        let bundle = self.bundle(file);
        let known = std::fs::read_to_string(bundle.join("Contents/Info.plist"));
        let known = known.ok().and_then(|text| plist_string(&text, "DSLId"));
        bundle.exists() && known.as_deref() != Some(id)
    }

    /// Launch Services sees a bundle that comes into `Applications` or goes from it by itself.
    fn changed(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::menu::Names;
    use dsl_integration_protocol::{App, FileType};

    #[test]
    fn lfr5_a_bundle_says_which_app_it_opens_and_what_that_opens() {
        let base = std::env::temp_dir().join(format!("dsl-bundles-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let opener = base.join("dsl-open");
        std::fs::write(&opener, "x").unwrap();
        let mut host = Host {
            folder: base.join("apps"),
        };
        let app = App {
            id: "org.x.Edit.desktop".into(),
            file_types: vec![FileType {
                mime: "text/plain".into(),
                extensions: vec!["txt".into()],
            }],
            ..App::default()
        };
        let names = Names {
            distribution: None,
            sandbox: false,
        };
        let shown = Shown {
            id: "dsl.ubuntu.org.x.Edit".into(),
            file: "Edit".into(),
            distribution: "ubuntu",
            app: &app,
            label: "R&D".into(),
            comment: String::new(),
            names: &names,
            opener: &opener,
            state: None,
        };
        host.write(&shown).unwrap();
        let path = base.join("apps/Edit.app/Contents");
        let text = std::fs::read_to_string(path.join("Info.plist")).unwrap();
        let value = |key: &str| plist_string(&text, key).unwrap();
        assert_eq!(value("CFBundleName"), "R&D");
        assert_eq!(value("DSLApp"), "org.x.Edit.desktop");
        assert!(text.contains("<string>Alternate</string>"));
        assert!(path.join("MacOS/dsl-open").is_file());
        assert!(!host.is_taken("Edit", &shown.id));
        assert!(host.is_taken("Edit", "another"));
        host.remove(&shown.id, "Edit").unwrap();
        assert!(!host.exists("Edit"));
        std::fs::remove_dir_all(base).unwrap();
    }
}
