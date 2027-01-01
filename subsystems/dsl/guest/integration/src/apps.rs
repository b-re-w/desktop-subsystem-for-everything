//! The apps a distribution has, from the `.desktop` files its packages installed.

use std::collections::{BTreeMap, BTreeSet};

use dsl_integration_protocol::{Action, App, FileType, Localized};
use dsx_base::desktop_entry::{group, list, unescape, value};

use crate::icons::Icons;
use crate::mime::Extensions;
use crate::tree::{Kind, Tree};

/// The most a `.desktop` file is read of: the longest ones have some hundred translations.
pub const MAX_ENTRY: usize = 1024 * 1024;

/// How deep the folders of `.desktop` files are followed.
const MAX_DEPTH: usize = 4;

/// The most apps of one distribution.
const MAX_APPS: usize = 4096;

/// Where programs are looked for that a `.desktop` file names without a path.
pub const PROGRAMS: [&str; 7] = [
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
    "/snap/bin",
];

/// The folders that hold what packages say of apps (`$XDG_DATA_HOME`, then `$XDG_DATA_DIRS` as a
/// distribution sets it with Flatpak and snap), the user's first: of two files with one id the
/// first counts.
pub fn data_folders(home: &str) -> Vec<String> {
    vec![
        format!("{home}/.local/share"),
        format!("{home}/.local/share/flatpak/exports/share"),
        "/var/lib/flatpak/exports/share".into(),
        "/usr/local/share".into(),
        "/usr/share".into(),
        "/var/lib/snapd/desktop".into(),
    ]
}

/// Every `.desktop` file by its id, with its path: a file in a folder has the folder's name and a
/// dash before its own.
pub fn entries(tree: &dyn Tree, data: &[String]) -> BTreeMap<String, String> {
    fn below(
        tree: &dyn Tree,
        folder: &str,
        before: &str,
        depth: usize,
        found: &mut BTreeMap<String, String>,
    ) {
        for (name, kind) in tree.list(folder) {
            let path = format!("{folder}/{name}");
            match kind {
                Kind::Folder if depth > 1 => {
                    below(tree, &path, &format!("{before}{name}-"), depth - 1, found);
                }
                Kind::File if name.ends_with(".desktop") && found.len() < MAX_APPS => {
                    found.entry(format!("{before}{name}")).or_insert(path);
                }
                _ => {}
            }
        }
    }
    let mut found = BTreeMap::new();
    for folder in data {
        let folder = format!("{folder}/applications");
        below(tree, &folder, "", MAX_DEPTH, &mut found);
    }
    found
}

/// The program `name` of the distribution: a path as it is, a name where programs are.
pub fn program(tree: &dyn Tree, name: &str) -> Option<String> {
    if name.starts_with('/') {
        return tree.runs(name).then(|| name.to_owned());
    }
    PROGRAMS
        .iter()
        .map(|folder| format!("{folder}/{name}"))
        .find(|path| tree.runs(path))
}

/// `key` in every language it is written in, of the lines `lines`.
fn localized<'a>(lines: impl Iterator<Item = (&'a str, &'a str)>, key: &str) -> Vec<Localized> {
    let mut texts: Vec<Localized> = Vec::new();
    for (name, value) in lines {
        let Some(rest) = name.strip_prefix(key) else {
            continue;
        };
        let language = match rest {
            "" => "",
            rest => match rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                Some(language) => language,
                None => continue,
            },
        };
        if !texts.iter().any(|text| text.language == language) {
            texts.push(Localized {
                language: language.into(),
                text: unescape(value),
            });
        }
    }
    texts
}

fn flag(text: &str, key: &str) -> bool {
    value(text, key).is_some_and(|value| value == "true")
}

/// The raw list `key`; its items' escapes are read with the list.
fn items(text: &str, key: &str) -> Vec<String> {
    group(text, "Desktop Entry")
        .find(|(name, _)| *name == key)
        .map(|(_, value)| list(value))
        .unwrap_or_default()
}

/// The app that the `.desktop` file `text` describes, without its icon and its files'
/// extensions. `None` for what a start menu does not list: a link or a folder, an entry that is
/// hidden or belongs to one desktop environment alone, and an app whose program is not there.
pub fn parse(tree: &dyn Tree, id: &str, text: &str) -> Option<App> {
    if value(text, "Type").is_some_and(|kind| kind != "Application")
        || flag(text, "Hidden")
        || flag(text, "NoDisplay")
        || !items(text, "OnlyShowIn").is_empty()
    {
        return None;
    }
    if let Some(wanted) = value(text, "TryExec") {
        program(tree, &wanted)?;
    }
    if value(text, "Exec").is_none() && !flag(text, "DBusActivatable") {
        return None;
    }
    let names = localized(group(text, "Desktop Entry"), "Name");
    if names.iter().all(|name| name.text.is_empty()) {
        return None;
    }
    let (mut file_types, mut url_schemes) = (Vec::new(), Vec::new());
    let mut seen = BTreeSet::new();
    for mime in items(text, "MimeType") {
        let mime = mime.to_ascii_lowercase();
        if !seen.insert(mime.clone()) {
            continue;
        }
        match mime.strip_prefix("x-scheme-handler/") {
            Some(scheme) => url_schemes.push(scheme.to_owned()),
            None => file_types.push(FileType {
                mime,
                extensions: Vec::new(),
            }),
        }
    }
    let actions = items(text, "Actions")
        .into_iter()
        .filter_map(|id| {
            let names = localized(group(text, &format!("Desktop Action {id}")), "Name");
            (!names.is_empty()).then_some(Action { id, names })
        })
        .collect();
    Some(App {
        id: id.to_owned(),
        names,
        comments: localized(group(text, "Desktop Entry"), "Comment"),
        icons: Vec::new(),
        file_types,
        url_schemes,
        terminal: flag(text, "Terminal"),
        actions,
        categories: items(text, "Categories"),
    })
}

/// The apps of the distribution whose files `tree` has, for the user whose home is `home`, by id.
pub fn apps(tree: &dyn Tree, home: &str) -> BTreeMap<String, App> {
    apps_in(tree, home, data_folders(home))
}

/// The apps that a desktop with files of its own brought, whose files `tree` has: those of its packages alone. All else
/// in it is the distribution's.
pub fn apps_of_desktop(tree: &dyn Tree) -> BTreeMap<String, App> {
    apps_in(tree, "/", packaged_folders())
}

/// The folders of what the packages of a system say of apps.
pub fn packaged_folders() -> Vec<String> {
    ["/usr/local/share", "/usr/share"]
        .map(str::to_owned)
        .to_vec()
}

fn apps_in(tree: &dyn Tree, home: &str, data: Vec<String>) -> BTreeMap<String, App> {
    let icons = Icons::new(tree, home, &data);
    let extensions = Extensions::read(tree, &data);
    entries(tree, &data)
        .into_iter()
        .filter_map(|(id, path)| {
            let text = tree.text(&path, MAX_ENTRY)?;
            let mut app = parse(tree, &id, &text)?;
            for kind in &mut app.file_types {
                kind.extensions = extensions.of(&kind.mime).to_vec();
            }
            if let Some(name) = value(&text, "Icon") {
                app.icons = icons.find(&name);
            }
            Some((id, app))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::Files;

    const EDITOR: &str = "\
[Desktop Entry]
Type=Application
Name=Text Editor
Name[ko]=텍스트 편집기
Comment=Edit text
Exec=editor %U
Icon=editor
MimeType=text/plain;x-scheme-handler/note;text/plain;
Categories=GNOME;Utility;
Actions=new;missing;

[Desktop Action new]
Name=New Window
Name[ko]=새 창
Exec=editor --new
";

    fn tree() -> Files {
        Files::default()
            .with("/usr/bin/editor", "")
            .with("/usr/share/applications/org.x.Editor.desktop", EDITOR)
            .with("/usr/share/mime/globs2", "50:text/plain:*.txt\n")
    }

    #[test]
    fn lfr5_an_installed_apps_file_becomes_an_app_with_every_language() {
        let apps = apps(&tree(), "/home/me");
        let app = &apps["org.x.Editor.desktop"];
        assert_eq!(app.names[1].language, "ko");
        assert_eq!(app.names[1].text, "텍스트 편집기");
        assert_eq!(app.file_types.len(), 1);
        assert_eq!(app.file_types[0].extensions, ["txt"]);
        assert_eq!(app.url_schemes, ["note"]);
        assert_eq!(app.actions.len(), 1);
        assert_eq!(app.actions[0].names[1].text, "새 창");
        assert_eq!(app.categories, ["GNOME", "Utility"]);
        assert!(!app.terminal);
    }

    #[test]
    fn lfr5_what_a_start_menu_does_not_list_is_left_out() {
        let with = |line: &str| format!("[Desktop Entry]\nType=Application\nName=X\n{line}\n");
        let tree = tree();
        for line in [
            "Exec=x\nNoDisplay=true",
            "Exec=x\nHidden=true",
            "Exec=x\nOnlyShowIn=GNOME;",
            "Exec=x\nTryExec=not-installed",
            "Comment=no command",
        ] {
            assert!(parse(&tree, "x.desktop", &with(line)).is_none(), "{line}");
        }
        assert!(parse(&tree, "x.desktop", "[Desktop Entry]\nType=Link\nName=X\n").is_none());
        for line in ["Exec=x\nTryExec=editor", "DBusActivatable=true"] {
            assert!(parse(&tree, "x.desktop", &with(line)).is_some(), "{line}");
        }
    }

    #[test]
    fn lfr5_the_users_file_wins_and_a_folder_is_part_of_the_id() {
        let mine = EDITOR.replace("Name=Text Editor", "Name=Mine");
        let tree = tree()
            .with(
                "/home/me/.local/share/applications/org.x.Editor.desktop",
                mine,
            )
            .with("/usr/share/applications/kde/tool.desktop", EDITOR);
        let apps = apps(&tree, "/home/me");
        assert_eq!(apps["org.x.Editor.desktop"].names[0].text, "Mine");
        assert!(apps.contains_key("kde-tool.desktop"));
    }

    #[test]
    fn lfr5_a_users_hidden_file_hides_the_packages_own() {
        let tree = tree().with(
            "/home/me/.local/share/applications/org.x.Editor.desktop",
            "[Desktop Entry]\nHidden=true\n",
        );
        assert!(apps(&tree, "/home/me").is_empty());
    }
}
