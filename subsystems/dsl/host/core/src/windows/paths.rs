//! Where a file that is copied or dragged is on the other side, when both sides see it: then it is
//! named and not copied, and a folder goes as well as a file.

use std::path::{Path, PathBuf};

use crate::integration::shares::Chosen;
use crate::integration::shell_folder::Places;
#[cfg(windows)]
use crate::integration::shell_folder::DRIVES_AT;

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

    /// The path on this computer of each of `files` of `distribution` that a program here can name.
    #[cfg(windows)]
    pub fn on_host(&self, distribution: &str, files: &[String]) -> Vec<String> {
        if files.is_empty() {
            return Vec::new();
        }
        let places = self.places(distribution);
        files
            .iter()
            .filter_map(|file| on_host(&places, distribution, file))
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

#[cfg(windows)]
fn on_host(places: &Places, distribution: &str, file: &str) -> Option<String> {
    let shown = shown_at(distribution);
    // A file of a drive is that file, and not one the distribution shows.
    let drive = (file.strip_prefix(DRIVES_AT))
        .and_then(|below| below.strip_prefix('/'))
        .map(|below| {
            let drives = dsl_integration_protocol::shares::DRIVES;
            places.host(&format!("{drives}:{below}"), &shown)
        });
    drive
        .and_then(Result::ok)
        .or_else(|| places.host(file, &shown).ok())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn l_fr5_a_file_has_a_path_on_both_sides() {
        let places = Places::with_drives(&[("c", r"C:\"), ("d", r"D:\")]);
        for (host, guest) in [
            (r"C:\Users\me\a b.txt", "/mnt/c/Users/me/a b.txt"),
            (r"D:\", "/mnt/d"),
            (r"\\dsx\ubuntu\home\me\x", "/home/me/x"),
        ] {
            let there = in_guest(&places, "ubuntu", Path::new(host));
            assert_eq!(there.as_deref(), Some(guest));
            assert_eq!(
                on_host(&places, "ubuntu", guest).as_deref(),
                Some(host),
                "{guest}"
            );
        }
        let other = Path::new(r"\\dsx\ubuntu-two\home\me\x");
        assert_eq!(in_guest(&places, "ubuntu", other), None);
        // A name that no file of Windows has, and a drive that is not there.
        assert_eq!(on_host(&places, "ubuntu", "/home/me/a:b"), None);
        assert_eq!(
            on_host(&places, "ubuntu", "/mnt/usb/x").as_deref(),
            Some(r"\\dsx\ubuntu\mnt\usb\x")
        );
    }
}
