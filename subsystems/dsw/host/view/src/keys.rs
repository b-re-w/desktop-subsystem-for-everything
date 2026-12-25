//! Which key of the registry a path stands for.
//!
//! The paths are the kernel's: `\REGISTRY\MACHINE\SOFTWARE\App`. Each key a program names is under
//! the app's own key. A key of the host's system shows through where the app has none of its own;
//! the keys of other apps of the host do not.

use crate::paths::{below, join, same, starts};
use crate::told::Told;

const MACHINE: &str = r"\REGISTRY\MACHINE";
const USERS: &str = r"\REGISTRY\USER";
/// Where Windows keeps the keys of 32-bit programs, below the key they name.
const NARROW: &str = "WOW6432Node";

/// Where the key a program names is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// The key as the program sees it, with the place of 32-bit programs written out.
    pub seen: String,
    /// The same key under the app's own.
    pub own: String,
    /// Whether the host's key shows where the app has none.
    pub shows: bool,
}

/// Keys of `SOFTWARE` that programs of 32 and 64 bits share, as Microsoft lists them ("Registry
/// Keys Affected by WOW64").
const SHARED: &[&str] = &[
    "Clients",
    "Policies",
    "RegisteredApplications",
    r"Microsoft\COM3",
    r"Microsoft\Cryptography\Calais\Current",
    r"Microsoft\Cryptography\Calais\Readers",
    r"Microsoft\Cryptography\Services",
    r"Microsoft\CTF\SystemShared",
    r"Microsoft\CTF\TIP",
    r"Microsoft\DFS",
    r"Microsoft\Driver Signing",
    r"Microsoft\EnterpriseCertificates",
    r"Microsoft\EventSystem",
    r"Microsoft\MSMQ",
    r"Microsoft\Non-Driver Signing",
    r"Microsoft\Notepad\DefaultFonts",
    r"Microsoft\OLE",
    r"Microsoft\RAS",
    r"Microsoft\RPC",
    r"Microsoft\Shared Tools\MSInfo",
    r"Microsoft\SystemCertificates",
    r"Microsoft\TermServLicensing",
    r"Microsoft\TransactionServer",
    r"Microsoft\Windows\CurrentVersion\App Paths",
    r"Microsoft\Windows\CurrentVersion\Control Panel\Cursors\Schemes",
    r"Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers",
    r"Microsoft\Windows\CurrentVersion\Explorer\DriveIcons",
    r"Microsoft\Windows\CurrentVersion\Explorer\KindMap",
    r"Microsoft\Windows\CurrentVersion\Group Policy",
    r"Microsoft\Windows\CurrentVersion\Policies",
    r"Microsoft\Windows\CurrentVersion\PreviewHandlers",
    r"Microsoft\Windows\CurrentVersion\Setup",
    r"Microsoft\Windows\CurrentVersion\Telephony\Locations",
    r"Microsoft\Windows NT\CurrentVersion\Console",
    r"Microsoft\Windows NT\CurrentVersion\FontDpi",
    r"Microsoft\Windows NT\CurrentVersion\FontLink",
    r"Microsoft\Windows NT\CurrentVersion\FontMapper",
    r"Microsoft\Windows NT\CurrentVersion\Fonts",
    r"Microsoft\Windows NT\CurrentVersion\FontSubstitutes",
    r"Microsoft\Windows NT\CurrentVersion\Gre_Initialize",
    r"Microsoft\Windows NT\CurrentVersion\Image File Execution Options",
    r"Microsoft\Windows NT\CurrentVersion\Language Pack",
    r"Microsoft\Windows NT\CurrentVersion\NetworkCards",
    r"Microsoft\Windows NT\CurrentVersion\Perflib",
    r"Microsoft\Windows NT\CurrentVersion\Ports",
    r"Microsoft\Windows NT\CurrentVersion\Print",
    r"Microsoft\Windows NT\CurrentVersion\ProfileList",
    r"Microsoft\Windows NT\CurrentVersion\Time Zones",
];

/// Keys of `Classes` that programs of 32 bits have of their own.
const APART: &[&str] = &[
    "CLSID",
    "DirectShow",
    "Interface",
    "Media Type",
    "MediaFoundation",
];

/// Keys of the machine's `SOFTWARE` that are the system's and its graphics drivers', which
/// programs inside use as they are. Every other one is of an app of the host.
const SYSTEMS: &[&str] = &[
    "Microsoft",
    "Classes",
    "Policies",
    "ODBC",
    "Khronos",
    "NVIDIA Corporation",
    "AMD",
    "ATI Technologies",
    "Intel",
];

/// Keys of the system that list the apps of the host.
const LISTS: &[&str] = &[
    r"Microsoft\Windows\CurrentVersion\Uninstall",
    r"Microsoft\Windows\CurrentVersion\App Paths",
    r"Microsoft\Windows\CurrentVersion\Run",
    r"Microsoft\Windows\CurrentVersion\RunOnce",
];

/// Keys every app has of its own from the start, below its own key. In each of them some key of the
/// host does not show, and only of a key that the app has too are the names gone through with
/// that in mind.
pub const FIRST: &[&str] = &[
    r"MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion",
    r"MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion",
    r"USER\SOFTWARE\Classes",
];

impl Told {
    /// Where the key at `path` is. `narrow` says that a 32-bit program's view of the registry is
    /// meant. `None` for a key that is neither the machine's nor the user's, which is left to the
    /// kernel.
    pub fn key(&self, path: &str, narrow: bool) -> Option<Key> {
        let path = self.key_seen(path);
        let user = join(USERS, &self.user);
        let user_classes = format!("{user}_Classes");
        let (root, name, rest) = if let Some(rest) = below(&path, MACHINE) {
            (MACHINE, "MACHINE", rest.to_owned())
        } else if let Some(rest) = below(&path, &user_classes) {
            (user.as_str(), "USER", join(r"SOFTWARE\Classes", rest))
        } else {
            (user.as_str(), "USER", below(&path, &user)?.to_owned())
        };
        let is_machine = name == "MACHINE";
        let rest = match below(&rest, "SOFTWARE") {
            Some(software) => join("SOFTWARE", &placed(software, narrow, is_machine)),
            None => rest,
        };
        let shows = match below(&rest, "SOFTWARE") {
            Some(software) => shows(software, is_machine),
            None => true,
        };
        Some(Key {
            seen: join(root, &rest),
            own: join(&join(&self.keys, name), &rest),
            shows,
        })
    }

    /// The kernel's name of the key at `path` as a program inside is told it: a key under the app's
    /// own is where the program put it. Any other name stays.
    pub fn key_seen(&self, path: &str) -> String {
        let Some(rest) = below(path, &self.keys) else {
            return path.to_owned();
        };
        if let Some(rest) = below(rest, "MACHINE") {
            return join(MACHINE, rest);
        }
        let Some(rest) = below(rest, "USER") else {
            return path.to_owned();
        };
        let user = join(USERS, &self.user);
        match below(rest, r"SOFTWARE\Classes") {
            // The user's classes are a hive of their own, and the host's libraries know keys of
            // `HKEY_CLASSES_ROOT` by its name.
            Some(classes) => join(&format!("{user}_Classes"), classes),
            None => join(&user, rest),
        }
    }

    /// Whether `path` is under the app's own key.
    pub fn is_own_key(&self, path: &str) -> bool {
        below(path, &self.keys).is_some()
    }
}

/// Where the key `rest` of `SOFTWARE` is for a program of 32 bits (`narrow`) or 64.
fn placed(rest: &str, narrow: bool, is_machine: bool) -> String {
    let (rest, narrow) = match below(rest, NARROW) {
        Some(inside) => match below(inside, "Classes") {
            // Windows links this name to the classes of 32-bit programs.
            Some(class) if !narrow && !class.is_empty() => (inside, true),
            Some(_) if !narrow => return join("Classes", NARROW),
            _ if narrow => (inside, true),
            _ => return rest.to_owned(),
        },
        None => (rest, narrow),
    };
    if !narrow {
        return rest.to_owned();
    }
    if let Some(class) = below(rest, "Classes") {
        return match below(class, NARROW) {
            Some(class) if !APART.iter().any(|apart| starts(class, apart)) && !class.is_empty() => {
                join("Classes", class)
            }
            None if APART.iter().any(|apart| starts(class, apart)) => {
                join(&join("Classes", NARROW), class)
            }
            _ => rest.to_owned(),
        };
    }
    if !is_machine || SHARED.iter().any(|shared| starts(rest, shared)) {
        return rest.to_owned();
    }
    join(NARROW, rest)
}

/// Whether the host's key `rest` of `SOFTWARE` shows to an app.
fn shows(rest: &str, is_machine: bool) -> bool {
    let rest = below(rest, NARROW).unwrap_or(rest);
    if rest.is_empty() {
        return true;
    }
    if LISTS.iter().any(|list| starts(rest, list)) {
        return false;
    }
    let first = rest.split('\\').next().unwrap_or(rest);
    if is_machine {
        SYSTEMS.iter().any(|system| same(first, system))
    } else {
        // The user's classes are those of the apps the user installed.
        same(first, "Microsoft") || same(first, "Policies")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::told::tests::told;

    const OWN: &str = r"\REGISTRY\USER\S-1-5-21-1\Software\DSW\app";

    fn key(path: &str, narrow: bool) -> Key {
        told().key(path, narrow).unwrap()
    }

    #[test]
    fn w_fr11_what_an_app_writes_to_the_registry_is_under_its_own_key() {
        let machine = key(r"\Registry\Machine\Software\App", false);
        assert_eq!(machine.own, format!(r"{OWN}\MACHINE\SOFTWARE\App"));
        let user = key(r"\REGISTRY\USER\S-1-5-21-1\Software\App", false);
        assert_eq!(user.own, format!(r"{OWN}\USER\SOFTWARE\App"));
        let class = key(r"\REGISTRY\USER\S-1-5-21-1_Classes\.app", false);
        assert_eq!(class.own, format!(r"{OWN}\USER\SOFTWARE\Classes\.app"));
        assert_eq!(told().key(r"\REGISTRY\USER\S-1-5-18\a", false), None);
        assert_eq!(told().key(r"\REGISTRY\A\{1}", false), None);
    }

    #[test]
    fn w_fr11_the_keys_of_the_hosts_apps_do_not_show() {
        for (path, shows) in [
            (r"\REGISTRY\MACHINE", true),
            (r"\REGISTRY\MACHINE\SOFTWARE", true),
            (r"\REGISTRY\MACHINE\SYSTEM\CurrentControlSet", true),
            (
                r"\REGISTRY\MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
                true,
            ),
            (
                r"\REGISTRY\MACHINE\SOFTWARE\WOW6432Node\Classes\CLSID",
                true,
            ),
            (r"\REGISTRY\MACHINE\SOFTWARE\Mozilla", false),
            (r"\REGISTRY\MACHINE\SOFTWARE\WOW6432Node\Mozilla", false),
            (
                r"\REGISTRY\MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\A",
                false,
            ),
            (
                r"\REGISTRY\USER\S-1-5-21-1\Control Panel\International",
                true,
            ),
            (r"\REGISTRY\USER\S-1-5-21-1\Software\Mozilla", false),
            (r"\REGISTRY\USER\S-1-5-21-1_Classes\.html", false),
        ] {
            assert_eq!(key(path, false).shows, shows, "{path}");
        }
    }

    #[test]
    fn w_fr11_an_app_has_a_key_of_its_own_wherever_one_of_the_hosts_is_hidden() {
        let machine = r"\REGISTRY\MACHINE\SOFTWARE";
        let narrow = join(machine, NARROW);
        for software in [machine, &narrow] {
            for hidden in LISTS.iter().chain(&["Mozilla"]) {
                let key = key(&join(software, hidden), false);
                assert!(!key.shows, "{hidden}");
                let above = key.own.rsplit_once('\\').unwrap().0;
                assert!(
                    FIRST.iter().any(|first| starts(&join(OWN, first), above)),
                    "{above}"
                );
            }
        }
        let user = key(r"\REGISTRY\USER\S-1-5-21-1\Software\Mozilla", false);
        let above = user.own.rsplit_once('\\').unwrap().0;
        assert!(starts(&join(OWN, FIRST[2]), above));
    }

    #[test]
    fn w_fr11_a_key_has_the_name_the_program_gave_it() {
        let told = told();
        for path in [
            r"\REGISTRY\MACHINE\SOFTWARE\App",
            r"\REGISTRY\USER\S-1-5-21-1\Control Panel",
            r"\REGISTRY\USER\S-1-5-21-1_Classes\.app",
        ] {
            let own = told.key(path, false).unwrap().own;
            assert!(told.is_own_key(&own));
            assert_eq!(told.key_seen(&own), path);
            // Naming it by its place leads to the same key.
            assert_eq!(told.key(&own, false).unwrap().own, own);
        }
    }

    #[test]
    fn w_fr11_programs_of_32_bits_have_their_own_keys_as_on_the_host() {
        let machine = r"\REGISTRY\MACHINE\SOFTWARE";
        for (named, meant) in [
            ("App", r"WOW6432Node\App"),
            ("", "WOW6432Node"),
            (r"WOW6432Node\App", r"WOW6432Node\App"),
            (r"Microsoft\OLE", r"Microsoft\OLE"),
            (r"WOW6432Node\Microsoft\OLE", r"Microsoft\OLE"),
            (r"Classes\.app", r"Classes\.app"),
            (r"Classes\CLSID\{1}", r"Classes\WOW6432Node\CLSID\{1}"),
            (
                r"WOW6432Node\Classes\CLSID\{1}",
                r"Classes\WOW6432Node\CLSID\{1}",
            ),
            (r"Classes\WOW6432Node\TypeLib\{1}", r"Classes\TypeLib\{1}"),
        ] {
            assert_eq!(
                key(&join(machine, named), true).seen,
                join(machine, meant),
                "{named}"
            );
        }
        // A 64-bit program names them in full.
        let named = join(machine, r"WOW6432Node\Microsoft\OLE");
        assert_eq!(key(&named, false).seen, named);
        let classes = key(&join(machine, r"WOW6432Node\Classes"), false).seen;
        assert_eq!(classes, join(machine, r"Classes\WOW6432Node"));
        let user = r"\REGISTRY\USER\S-1-5-21-1\SOFTWARE\App";
        assert_eq!(key(user, true).seen, user);
    }
}
