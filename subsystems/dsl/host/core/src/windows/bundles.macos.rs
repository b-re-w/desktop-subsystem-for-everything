//! The apps' window programs on a Mac: each app's runs from a bundle of its own, so that the Dock and the
//! menu bar have the app's name and picture. The bundles are in DSL's own folder, where neither Launchpad
//! nor Spotlight shows them: an app's entry there is another bundle, which opens it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use dsx_base::app_bundle::{identifier_part, plist_strings, xml_escape, LOCALIZATIONS};
use dsx_base::icon_files::icns;
use dsx_window::compositor::window_hosts::PACKAGE_ARGUMENT;

use super::names::{APP_WINDOW, PICTURES_ARGUMENT, STATE_ARGUMENT};
use super::tasks::App;
use crate::layout;

const PREFIX: &str = "org.thisisthepy.dsl.window.";

/// Starts the apps' window programs.
pub struct Bundles {
    /// The program that every bundle has a copy of.
    program: PathBuf,
    state: PathBuf,
    folder: PathBuf,
    pictures: String,
}

/// The bundle's `Info.plist`. `build` says which program is in it.
fn plist(package: &str, name: &str, has_icon: bool, build: &str) -> String {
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
    string("CFBundleExecutable", APP_WINDOW);
    if has_icon {
        string("CFBundleIconFile", "icon");
    }
    let identifier = format!("{PREFIX}{}", identifier_part(package));
    string("CFBundleIdentifier", &identifier);
    string("CFBundleInfoDictionaryVersion", "6.0");
    string("CFBundleName", name);
    string("CFBundleDisplayName", name);
    string("CFBundlePackageType", "APPL");
    string("CFBundleShortVersionString", "1.0");
    string("LSMinimumSystemVersion", "13.0");
    string("DSLBuild", build);
    text.push_str("<key>NSHighResolutionCapable</key><true/>\n");
    text.push_str(&plist_strings("CFBundleLocalizations", &LOCALIZATIONS));
    text.push_str("</dict>\n</plist>\n");
    text
}

impl Bundles {
    pub fn new(state: &Path, pictures: String) -> Result<Bundles, String> {
        Ok(Bundles {
            program: super::handed::beside(APP_WINDOW)?,
            state: state.to_owned(),
            folder: layout::window_programs(state),
            pictures,
        })
    }

    /// Which program this is, so that a bundle of the one before an update is made anew.
    fn build(&self) -> std::io::Result<String> {
        let about = std::fs::metadata(&self.program)?;
        let changed = about.modified()?.duration_since(std::time::UNIX_EPOCH);
        let changed = changed.unwrap_or_default().as_nanos();
        Ok(format!("{}.{changed}", about.len()))
    }

    /// The bundle of `package`, made when there is none of this app as it is now.
    fn bundle(&self, package: &str, app: Option<&App>) -> std::io::Result<PathBuf> {
        let name = app.map_or(package, |app| app.name.as_str());
        let icon = app
            .filter(|app| !app.icon_png.is_empty())
            .and_then(|app| icns(&[app.icon_png.as_slice()]).ok());
        let build = self.build()?;
        let text = plist(package, name, icon.is_some(), &build);
        let bundle = self.folder.join(format!("{package}.app"));
        let read = |file: &str| std::fs::read(bundle.join("Contents").join(file)).ok();
        let before = read("Info.plist");
        let is_there = if icon.is_some() {
            before.as_deref() == Some(text.as_bytes()) && read("Resources/icon.icns") == icon
        } else {
            // The app has not said its picture yet: the one from before is still right.
            let with_icon = plist(package, name, true, &build);
            before.is_some_and(|had| had == text.as_bytes() || had == with_icon.as_bytes())
        };
        if is_there {
            return Ok(bundle);
        }
        // Made beside its place, so that none is ever half there.
        let fresh = self.folder.join(format!(".{package}.new"));
        let contents = fresh.join("Contents");
        let _ = std::fs::remove_dir_all(&fresh);
        std::fs::create_dir_all(contents.join("MacOS"))?;
        std::fs::create_dir_all(contents.join("Resources"))?;
        if let Some(icon) = &icon {
            std::fs::write(contents.join("Resources/icon.icns"), icon)?;
        }
        std::fs::write(contents.join("Info.plist"), &text)?;
        // The file system has the copy's content once with the program's.
        std::fs::copy(&self.program, contents.join("MacOS").join(APP_WINDOW))?;
        match std::fs::remove_dir_all(&bundle) {
            Err(why) if why.kind() != std::io::ErrorKind::NotFound => return Err(why),
            _ => std::fs::rename(&fresh, &bundle)?,
        }
        Ok(bundle)
    }

    /// Starts the window program of `package`, which is told of `app`'s name and picture again when it
    /// has windows.
    pub fn start(&self, package: &str, app: Option<&App>) -> Result<(), String> {
        let bundle = (self.bundle(package, app))
            .map_err(|why| format!("{package} has no program for its windows: {why}"))?;
        let mut started = Command::new("/usr/bin/open")
            .args(["-n", "-a"])
            .arg(&bundle)
            .args(["--args", STATE_ARGUMENT])
            .arg(&self.state)
            .args([PACKAGE_ARGUMENT, package])
            .args([PICTURES_ARGUMENT, self.pictures.as_str()])
            .stdin(Stdio::null())
            .spawn()
            .map_err(|why| format!("{}: {why}", bundle.display()))?;
        // It ends once the program runs, and says why it does not in the log.
        super::wm::aside("dsl-wm-open", move || {
            let _ = started.wait();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_base::app_bundle::plist_string;

    #[test]
    fn l_fr4_an_apps_window_program_has_the_apps_name() {
        let base = std::env::temp_dir().join(format!("dsl-window-bundles-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let program = base.join(APP_WINDOW);
        std::fs::write(&program, "one").unwrap();
        let bundles = Bundles {
            program: program.clone(),
            state: base.clone(),
            folder: base.join("programs"),
            pictures: "p".to_owned(),
        };
        let made = bundles.bundle("dsl.ubuntu.org_x", None).unwrap();
        let has = |file: &str| std::fs::read_to_string(made.join("Contents").join(file)).unwrap();
        let text = has("Info.plist");
        let name = plist_string(&text, "CFBundleName");
        assert_eq!(name.as_deref(), Some("dsl.ubuntu.org_x"));
        assert_eq!(has(&format!("MacOS/{APP_WINDOW}")), "one");
        // The same again changes nothing, and another program is in it at the next start.
        std::fs::write(made.join("mark"), "").unwrap();
        bundles.bundle("dsl.ubuntu.org_x", None).unwrap();
        assert!(made.join("mark").exists());
        std::fs::write(&program, "another").unwrap();
        bundles.bundle("dsl.ubuntu.org_x", None).unwrap();
        assert_eq!(has(&format!("MacOS/{APP_WINDOW}")), "another");
        assert!(!made.join("mark").exists());
        std::fs::remove_dir_all(base).unwrap();
    }
}
