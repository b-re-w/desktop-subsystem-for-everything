//! Which file each app of a distribution is run from. The kernel is told them, and a process that runs one
//! goes by the app's name for the host, whoever started it: the session's manager, a shell or another app.
//!
//! A file that is not one app's alone is left out: a program that runs others, such as an interpreter or
//! what starts the apps of a package system, and a file that two apps are run from. What the host opens of
//! those is named as it is opened.

use std::collections::BTreeMap;

use crate::apps::program;
use crate::exec::commands;
use crate::tree::Tree;

/// Programs that run whatever they are told to.
const RUN_OTHERS: [&str; 24] = [
    "bash",
    "busctl",
    "bwrap",
    "dash",
    "dbus-launch",
    "dbus-run-session",
    "electron",
    "env",
    "flatpak",
    "gapplication",
    "gio",
    "gjs",
    "gjs-console",
    "gtk-launch",
    "java",
    "mono",
    "node",
    "pkexec",
    "sh",
    "snap",
    "sudo",
    "wine",
    "xdg-open",
    "xterm",
];

/// Those whose files have the number of their version in the name.
const WITH_VERSIONS: [&str; 5] = ["electron", "lua", "perl", "python", "ruby"];

fn runs_others(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let of_a_version = |it: &str| {
        let rest = name.strip_prefix(it);
        rest.is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    };
    RUN_OTHERS.contains(&name) || WITH_VERSIONS.iter().any(|it| of_a_version(it))
}

/// The file that the entry `text` at `path` runs, behind every link, unless others are run by it.
fn own(tree: &dyn Tree, text: &str, path: &str) -> Option<String> {
    let lines = commands(text, path, "", &[], "").ok()?;
    let program = program(tree, lines.first()?.first()?)?;
    let file = tree.behind(&program)?;
    (!runs_others(&program) && !runs_others(&file)).then_some(file)
}

/// The files that are one app's each, of the apps that were added.
#[derive(Default)]
pub struct OwnPrograms(BTreeMap<String, Option<String>>);

impl OwnPrograms {
    /// The app `id`, whose entry `text` is at `path`.
    pub fn add(&mut self, tree: &dyn Tree, id: &str, text: &str, path: &str) {
        if let Some(file) = own(tree, text, path) {
            let first = !self.0.contains_key(&file);
            self.0.insert(file, first.then(|| id.to_owned()));
        }
    }

    /// Each file, and the app it is.
    pub fn each(self) -> Vec<(String, String)> {
        let known = |(file, app): (String, Option<String>)| Some((file, app?));
        self.0.into_iter().filter_map(known).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::Files;

    fn of(tree: &Files, apps: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut own = OwnPrograms::default();
        for (id, exec) in apps {
            let text = format!("[Desktop Entry]\nName=X\nExec={exec}\n");
            own.add(tree, id, &text, "/usr/share/applications/x.desktop");
        }
        own.each()
    }

    #[test]
    fn l_fr28_an_app_is_the_file_behind_the_name_its_entry_runs() {
        let tree = (Files::default())
            .with("/usr/bin/calculator", "")
            .with("/usr/bin/office", "-> /usr/lib/office/program/soffice")
            .with("/usr/lib/office/program/soffice", "");
        let found = of(
            &tree,
            &[
                ("calc.desktop", "calculator --new %U"),
                ("office.desktop", "\"/usr/bin/office\" %F"),
                ("gone.desktop", "not-installed"),
            ],
        );
        let own = |file: &str, app: &str| (file.to_owned(), app.to_owned());
        assert_eq!(
            found,
            [
                own("/usr/bin/calculator", "calc.desktop"),
                own("/usr/lib/office/program/soffice", "office.desktop"),
            ]
        );
    }

    #[test]
    fn l_fr28_a_file_that_is_not_one_apps_names_nobody() {
        let tree = (Files::default())
            .with("/usr/bin/flatpak", "")
            .with("/usr/bin/snap", "")
            .with("/snap/bin/firefox", "-> /usr/bin/snap")
            .with("/usr/bin/python3", "-> /usr/bin/python3.14")
            .with("/usr/bin/python3.14", "")
            .with("/usr/bin/office", "")
            .with("/usr/bin/pythonista", "");
        let found = of(
            &tree,
            &[
                ("a.desktop", "flatpak run org.a"),
                ("firefox.desktop", "/snap/bin/firefox %u"),
                ("b.desktop", "python3 /usr/share/b/main.py"),
                ("writer.desktop", "office --writer"),
                ("calc.desktop", "office --calc"),
                ("draw.desktop", "office --draw"),
                ("p.desktop", "pythonista"),
            ],
        );
        assert_eq!(
            found,
            [("/usr/bin/pythonista".to_owned(), "p.desktop".to_owned())]
        );
    }
}
