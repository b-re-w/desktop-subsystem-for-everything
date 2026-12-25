//! What the desktop of the host keeps of the programs a user started from it: when and how often,
//! the names it showed, and the files they opened last. It writes these into the user's own keys
//! and folders, for every program, and nothing takes out those of an app that is removed.

use dsw_view::paths::{below, same};
use windows::core::HSTRING;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{
    ApplicationDestinations, DestinationList, IApplicationDestinations, ICustomDestinationList,
};
use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

use crate::keys;

/// The user's own folder of the start menu's programs, as a start from there is written down.
const PROGRAMS: &str = "{A77F5D77-2E2B-44C3-A6A2-ABA601054A51}";
const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer";
const NAMES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";

/// What an app is known by to the desktop.
pub struct Known<'a> {
    /// What the identifiers of its windows and entries begin with.
    pub first: &'a str,
    /// The names of its entries in the start menu.
    pub entries: &'a [String],
    /// The folder of its container.
    pub folder: Option<&'a str>,
}

impl Known<'_> {
    /// Whether the desktop's `name` for a program is one of the app's.
    fn is(&self, name: &str) -> bool {
        let starts = |first: &str| {
            let length = first.chars().count();
            same(&name.chars().take(length).collect::<String>(), first)
        };
        starts(self.first)
            || self
                .folder
                .is_some_and(|folder| below(name, folder).is_some())
            || below(name, PROGRAMS)
                .is_some_and(|file| self.entries.iter().any(|entry| same(entry, file)))
    }
}

/// The names of the list of starts are written with each letter moved by half of the alphabet.
fn moved(name: &str) -> String {
    let by = |letter: char, first: u8| char::from((letter as u8 - first + 13) % 26 + first);
    name.chars()
        .map(|letter| match letter {
            'a'..='z' => by(letter, b'a'),
            'A'..='Z' => by(letter, b'A'),
            other => other,
        })
        .collect()
}

/// Takes the app out of the desktop's lists. The desktop goes on when one cannot be read, and so
/// does this: none of them has anything of the app but its names.
pub fn forget(app: &Known) -> Result<(), String> {
    forget_below(EXPLORER, NAMES, app)
}

fn forget_below(explorer: &str, names: &str, app: &Known) -> Result<(), String> {
    let starts = format!(r"{explorer}\UserAssist");
    for list in keys::below(HKEY_CURRENT_USER, &starts)? {
        let list = format!(r"{starts}\{list}\Count");
        keys::remove_values(&list, |name| app.is(&moved(name)))?;
    }
    let uses = format!(r"{explorer}\FeatureUsage");
    for list in keys::below(HKEY_CURRENT_USER, &uses)? {
        keys::remove_values(&format!(r"{uses}\{list}"), |name| app.is(name))?;
    }
    keys::remove_values(names, |name| app.is(name))
}

/// Takes out what the desktop lists of the files that the windows with the identifier `id` opened.
pub fn forget_files(id: &str) {
    let id = HSTRING::from(id);
    // SAFETY: the caller entered an apartment, and the text ends with a zero. Lists that are not
    // there are refused, which leaves nothing to do.
    unsafe {
        let opened: windows::core::Result<IApplicationDestinations> =
            CoCreateInstance(&ApplicationDestinations, None, CLSCTX_INPROC_SERVER);
        if let Ok(opened) = opened {
            if opened.SetAppID(&id).is_ok() {
                let _ = opened.RemoveAllDestinations();
            }
        }
        let own: windows::core::Result<ICustomDestinationList> =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER);
        if let Ok(own) = own {
            let _ = own.DeleteList(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_the_desktop_forgets_an_app_that_is_removed_and_no_other() {
        let root = format!(r"Software\DSW-Test-{}.starts", std::process::id());
        let explorer = format!(r"{root}\Explorer");
        let starts = format!(r"{explorer}\UserAssist\{{F4E57C4B}}\Count");
        let uses = format!(r"{explorer}\FeatureUsage\AppLaunch");
        let names = format!(r"{root}\MuiCache");
        let folder = r"C:\Users\Me\AppData\Local\Packages\dsw.app\AC";
        let entry = format!(r"{PROGRAMS}\App (Sandbox).lnk");
        let other = format!(r"{PROGRAMS}\App.lnk");
        let program = format!(r"{folder}\S\C\App\app.exe.FriendlyAppName");
        let write = |key: &str, all: &[&str]| {
            let all: Vec<_> = all.iter().map(|name| (*name, 1)).collect();
            keys::write(key, &[], &all).unwrap();
        };
        let ids = ["DSW.app.App", "DSW.app-2.App", "Company.App"];
        let written = [ids[0], ids[1], &entry, &other].map(moved);
        assert_eq!(written[0], "QFJ.ncc.Ncc");
        write(&starts, &written.each_ref().map(|name| name.as_str()));
        write(&uses, &ids);
        write(&names, &[&program, "LangID"]);

        let app = Known {
            first: "DSW.app.",
            entries: &["App (Sandbox).lnk".to_owned()],
            folder: Some(folder),
        };
        let done = forget_below(&explorer, &names, &app);
        let left = [&starts, &uses, &names].map(|key| {
            let mut names = keys::values(HKEY_CURRENT_USER, key).unwrap();
            names.sort();
            names
        });
        keys::remove_one(&root).unwrap();
        done.unwrap();
        let mut others = [moved(ids[1]), moved(&other)];
        others.sort();
        assert_eq!(left[0], others);
        assert_eq!(left[1], [ids[2], ids[1]]);
        assert_eq!(left[2], ["LangID"]);
    }
}
