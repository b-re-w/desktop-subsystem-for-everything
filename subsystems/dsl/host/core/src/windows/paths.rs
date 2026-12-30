//! Where a file that is copied or dragged is on the other side, when both sides see it: then it is
//! named and not copied, and a folder goes as well as a file.

use std::path::{Path, PathBuf};

use dsx_guest_windows::types::ClipFile;

use crate::integration::shares::Chosen;
use crate::integration::shell_folder::Places;

/// Finds files by what each distribution sees of the host now.
#[derive(Clone)]
pub struct Paths {
    state: PathBuf,
}

impl Paths {
    pub fn new(state: &Path) -> Paths {
        Paths {
            state: state.to_owned(),
        }
    }

    fn places(&self, distribution: &str) -> Places {
        Places::of(&Chosen::read(&self.state, distribution))
    }

    /// The path in `distribution` of each of the host's `files`, empty for one that it does not
    /// see, or that has a place there only its kernel knows.
    pub fn in_guest(&self, distribution: &str, files: &[PathBuf]) -> Vec<String> {
        if files.is_empty() {
            return Vec::new();
        }
        let places = self.places(distribution);
        files
            .iter()
            .map(|file| in_guest(&places, distribution, file).unwrap_or_default())
            .collect()
    }

    /// The path on this computer of each of `files` of `distribution`; `None` for one that no program
    /// here can name.
    pub fn on_host(&self, distribution: &str, files: &[ClipFile]) -> Vec<Option<String>> {
        if files.is_empty() {
            return Vec::new();
        }
        let places = self.places(distribution);
        files
            .iter()
            .map(|file| on_host(&places, distribution, file))
            .collect()
    }
}

/// Where Windows programs find the files of `distribution`.
#[cfg(windows)]
fn shown_at(distribution: &str) -> String {
    format!(r"{}\{distribution}", crate::programs::SHOWN_AT)
}

fn in_guest(places: &Places, distribution: &str, file: &Path) -> Option<String> {
    let file = file.to_str()?;
    #[cfg(windows)]
    {
        // One of its own files, which a Windows program had open there.
        let own = shown_at(distribution);
        let below = (file.get(..own.len()))
            .filter(|begins| begins.eq_ignore_ascii_case(&own))
            .map(|_| file[own.len()..].replace('\\', "/"));
        if let Some(below) = below.filter(|below| below.is_empty() || below.starts_with('/')) {
            return Some(if below.is_empty() { "/".into() } else { below });
        }
    }
    #[cfg(not(windows))]
    let _ = distribution;
    let path = places.guest(file).ok()?;
    path.starts_with('/').then_some(path)
}

fn on_host(places: &Places, distribution: &str, file: &ClipFile) -> Option<String> {
    // One of the host's own is that file, and not one the distribution shows.
    if !file.place.is_empty() {
        // Only what the distribution sees: it says the place itself.
        let own = !file.place.starts_with('/');
        return own.then(|| places.host(&file.place, "").ok()).flatten();
    }
    #[cfg(windows)]
    return places.host(&file.path, &shown_at(distribution)).ok();
    // This host shows nothing of a distribution's own files.
    #[cfg(not(windows))]
    {
        let _ = distribution;
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn file(path: &str, place: &str) -> ClipFile {
        ClipFile {
            path: path.to_owned(),
            place: place.to_owned(),
            ..ClipFile::default()
        }
    }

    #[test]
    fn l_fr5_a_file_has_a_path_on_both_sides() {
        let places = Places::with_drives(&[("c", r"C:\"), ("d", r"D:\")]);
        for (host, guest, place) in [
            (
                r"C:\Users\me\a b.txt",
                "/mnt/c/Users/me/a b.txt",
                "drives:c/Users/me/a b.txt",
            ),
            (r"D:\", "/mnt/d", "drives:d"),
            (r"\\dsx\ubuntu\home\me\x", "/home/me/x", ""),
        ] {
            let there = in_guest(&places, "ubuntu", Path::new(host));
            assert_eq!(there.as_deref(), Some(guest));
            let back = on_host(&places, "ubuntu", &file(guest, place));
            assert_eq!(back.as_deref(), Some(host), "{guest}");
        }
        let other = Path::new(r"\\dsx\ubuntu-two\home\me\x");
        assert_eq!(in_guest(&places, "ubuntu", other), None);
        // A name that no file of Windows has, and places that the distribution does not see.
        for wrong in [
            file("/home/me/a:b", ""),
            file("/mnt/z/x", "drives:z/x"),
            file("/home/me/x", "share-1:x"),
            file("/x", "/etc"),
        ] {
            assert_eq!(on_host(&places, "ubuntu", &wrong), None, "{wrong:?}");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn l_fr5_a_file_in_a_folder_of_the_hosts_is_named_and_one_of_the_guests_own_is_not() {
        let places = Places::with_drives(&[("HD", "/"), ("usb", "/media/me/usb")]);
        let on_host = |path: &str, place: &str| {
            let file = ClipFile {
                path: path.to_owned(),
                place: place.to_owned(),
                ..ClipFile::default()
            };
            on_host(&places, "ubuntu", &file)
        };
        let there = on_host("/mnt/usb/a b", "drives:usb/a b");
        assert_eq!(there.as_deref(), Some("/media/me/usb/a b"));
        assert_eq!(on_host("/home/me/x", ""), None);
        assert_eq!(on_host("/mnt/no/x", "drives:no/x"), None);
        let seen = in_guest(&places, "ubuntu", Path::new("/media/me/usb/a b"));
        assert_eq!(seen.as_deref(), Some("/mnt/usb/a b"));
    }
}
