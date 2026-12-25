//! Which file a path stands for.

use crate::paths::{below, join, same};
use crate::told::Told;

/// Where the file a program names is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Where the path says: the host's kernel answers for it.
    Host,
    /// In the app's own folder, at this path.
    Own(String),
    /// In the folder of the host's system, which every program needs. What the app wrote there is
    /// in its own folder at this path, and comes first.
    System(String),
    /// In a folder the user opened to the app, which the host's program opens for it.
    Offered,
}

/// What a program of 32 bits calls the system's own folder of 64 bits, and the two folders.
const SYSNATIVE: &str = "Sysnative";
const SYSTEM32: &str = "System32";
const SYSWOW64: &str = "SysWOW64";

impl Told {
    /// Where the file at `path` is, a full path with its drive as the program inside sees it.
    /// `narrow` says that the program is one of 32 bits on a system of 64.
    pub fn file(&self, path: &str, narrow: bool) -> Place {
        let mut letters = path.chars();
        let (Some(drive), Some(':')) = (letters.next(), letters.next()) else {
            return Place::Host;
        };
        let rest = letters.as_str();
        // `C:` alone is the volume, not a folder of it.
        if !drive.is_ascii_alphabetic() || !rest.starts_with('\\') {
            return Place::Host;
        }
        let rest = rest.trim_matches('\\');
        // The kernel takes these for names of files, and they would lead out of the app's folder
        // if a program joined them again.
        if rest.split('\\').any(|name| name == "." || name == "..") {
            return Place::Host;
        }
        if below(path, &self.profile).is_some() || below(path, &self.programs).is_some() {
            return Place::Host;
        }
        let own = |rest: &str| {
            join(
                &self.files,
                &join(&drive.to_ascii_uppercase().to_string(), rest),
            )
        };
        if let Some(inside) = below(path, &self.system) {
            let (first, after) = inside.split_once('\\').unwrap_or((inside, ""));
            let actual = if same(first, SYSNATIVE) && narrow {
                SYSTEM32
            } else if same(first, SYSTEM32) && narrow {
                SYSWOW64
            } else {
                return Place::System(own(rest));
            };
            let folder = &rest[..rest.len() - inside.len()];
            return Place::System(own(&format!("{folder}{}", join(actual, after))));
        }
        if self
            .folders
            .iter()
            .any(|(folder, _)| below(path, folder).is_some())
        {
            return Place::Offered;
        }
        Place::Own(own(rest))
    }

    /// The path a program inside sees the file at `path` under: a file in the app's folder is on
    /// the app's drive, and the copy of a program is where it was copied from. Any other path stays
    /// as it is.
    pub fn seen(&self, path: &str) -> String {
        let of_copy = || {
            let rest = (!self.copies.is_empty()).then(|| below(path, &self.copies))??;
            Some(rest.split_once('\\')?.1)
        };
        let Some(rest) = below(path, &self.files).or_else(of_copy) else {
            return path.to_owned();
        };
        let (drive, rest) = rest.split_once('\\').unwrap_or((rest, ""));
        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
            format!(r"{drive}:\{rest}")
        } else {
            path.to_owned()
        }
    }

    /// The path of a file the kernel names by its device, or `None` for one that is on no drive.
    pub fn on_a_drive(&self, device_path: &str) -> Option<String> {
        self.drives.iter().find_map(|(drive, device)| {
            let rest = below(device_path, device)?;
            Some(format!(r"{drive}:\{rest}"))
        })
    }

    /// Whether the folder offered at or above `path` may be written to.
    pub fn may_write(&self, path: &str) -> bool {
        self.folders
            .iter()
            .any(|(folder, writes)| *writes && below(path, folder).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::told::tests::told;

    fn own(rest: &str) -> String {
        format!(r"C:\Users\me\AppData\Local\Packages\dsw.app\AC\S\{rest}")
    }

    #[test]
    fn w_fr11_what_an_app_installs_is_in_its_own_folder() {
        let told = told();
        assert_eq!(
            told.file(r"C:\Program Files\App\app.exe", false),
            Place::Own(own(r"C\Program Files\App\app.exe"))
        );
        assert_eq!(told.file(r"d:\", false), Place::Own(own("D")));
        // The user's own files are not there for an app they were not opened to.
        assert_eq!(
            told.file(r"C:\Users\me\Documents\diary.txt", false),
            Place::Own(own(r"C\Users\me\Documents\diary.txt"))
        );
    }

    #[test]
    fn w_fr11_the_system_is_the_hosts_and_changes_to_it_are_the_apps() {
        let told = told();
        assert_eq!(
            told.file(r"C:\WINDOWS\System32\a.dll", false),
            Place::System(own(r"C\WINDOWS\System32\a.dll"))
        );
        // Programs of 32 bits have a folder of their own under the same name.
        assert_eq!(
            told.file(r"C:\Windows\System32\a.dll", true),
            Place::System(own(r"C\Windows\SysWOW64\a.dll"))
        );
        assert_eq!(
            told.file(r"C:\Windows\Sysnative\a.dll", true),
            Place::System(own(r"C\Windows\System32\a.dll"))
        );
        assert_eq!(
            told.file(r"C:\Windows\System32", true),
            Place::System(own(r"C\Windows\SysWOW64"))
        );
    }

    #[test]
    fn w_fr11_a_folder_is_open_only_when_the_user_opened_it() {
        let told = told();
        assert_eq!(told.file(r"E:\Photos\a.jpg", false), Place::Offered);
        assert_eq!(told.file(r"E:\Photos", false), Place::Offered);
        assert!(matches!(
            told.file(r"E:\Photos2\a.jpg", false),
            Place::Own(_)
        ));
        assert!(!told.may_write(r"E:\Photos\a.jpg"));
        assert!(told.may_write(r"E:\Work\a.txt"));
        assert_eq!(told.file(r"E:\Photos\..\Taxes\a.pdf", false), Place::Host);
    }

    #[test]
    fn w_fr11_a_path_in_the_apps_folder_is_seen_on_its_drive() {
        let told = told();
        let path = own(r"C\Program Files\App\app.exe");
        assert_eq!(told.seen(&path), r"C:\Program Files\App\app.exe");
        assert_eq!(told.seen(&own("C")), r"C:\");
        let copy = join(&told.copies, &crate::copies::place(3, r"E:\Work\app.exe"));
        assert_eq!(told.seen(&copy), r"E:\Work\app.exe");
        assert_eq!(told.seen(&told.copies), told.copies);
        assert_eq!(told.seen(r"C:\Windows"), r"C:\Windows");
        assert_eq!(
            told.on_a_drive(r"\Device\HarddiskVolume3\Windows\Fonts")
                .as_deref(),
            Some(r"C:\Windows\Fonts")
        );
        assert_eq!(told.on_a_drive(r"\Device\HarddiskVolume33\a"), None);
        assert_eq!(told.on_a_drive(r"\Device\NamedPipe\a"), None);
    }

    #[test]
    fn w_fr11_volumes_devices_and_the_apps_profile_are_left_to_the_kernel() {
        let told = told();
        for path in [
            "C:",
            "CONIN$",
            r"C:\Users\me\AppData\Local\Packages\dsw.app\AC\Temp\a",
            r"C:\Program Files\DSW\dsw-inside64.dll",
        ] {
            assert_eq!(told.file(path, false), Place::Host, "{path}");
        }
    }
}
