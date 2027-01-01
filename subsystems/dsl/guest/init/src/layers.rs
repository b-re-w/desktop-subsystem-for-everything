//! The layers of a distribution's files as the overlay file system puts them together: what it shows of them,
//! and how a file that DSL adds stays seen.
//!
//! The file system marks a folder as opaque when it is all that is to be seen at its place, and looks for
//! nothing below it. It does so for a folder made where one was deleted, and for a new one that is renamed
//! into its place, which is how `dpkg` makes each folder of a package. Nothing was below at that time. What DSL
//! adds there at a later start would never be seen.

use std::fs;
#[cfg(target_os = "linux")]
use std::io;
use std::path::{Path, PathBuf};

/// The mark of an opaque folder, whose value is then [`OPAQUE`]. Only root may set this one, so the tests have
/// another.
#[cfg(target_os = "linux")]
const MARK: &std::ffi::CStr = if cfg!(test) {
    c"user.overlay.opaque"
} else {
    c"trusted.overlay.opaque"
};
#[cfg(target_os = "linux")]
const OPAQUE: &[u8] = b"y";

/// The user's changes to a distribution, and the publisher's files.
#[derive(Clone, Copy)]
pub struct Layers<'a> {
    pub user: &'a Path,
    pub image: &'a Path,
}

impl Layers<'_> {
    /// Whether the distribution has something at `path`, DSL's own aside.
    pub fn has(&self, path: &str) -> bool {
        self.find(path).is_some()
    }

    /// The bytes of the file at `path`.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        fs::read(self.find(path)?).ok()
    }

    /// Where the file is that the distribution has at `path`.
    pub fn find(&self, path: &str) -> Option<PathBuf> {
        let user = self.user.join(path);
        let mut image_is_seen = true;
        for folder in folders_of(Path::new(path)) {
            let folder = self.user.join(folder);
            match fs::symlink_metadata(&folder) {
                Ok(about) if is_deleted(&about) => return None,
                Ok(about) if about.is_dir() => image_is_seen &= !is_opaque(&folder),
                _ => break,
            }
        }
        match fs::symlink_metadata(&user) {
            Ok(about) => (!is_deleted(&about)).then_some(user),
            Err(_) if !image_is_seen => None,
            Err(_) => {
                let image = self.image.join(path);
                fs::symlink_metadata(&image).is_ok().then_some(image)
            }
        }
    }

    /// Has what DSL adds at `path` be seen through the folders that the user's layer has on the way, before the
    /// layers are put together. Everything else looks as it did: what the user deleted stays deleted, and so does
    /// DSL's file when that is what was deleted. Gives the folders that were changed.
    #[cfg(target_os = "linux")]
    pub fn uncover(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let mut changed = Vec::new();
        for folder in folders_of(path) {
            let user = self.user.join(folder);
            match fs::symlink_metadata(&user) {
                Ok(about) if about.is_dir() => {}
                // Nothing of the user's is on the way, or a deletion or a file is, which stands.
                _ => break,
            }
            if !is_opaque(&user) {
                continue;
            }
            // First each name of the publisher's that the mark kept away, so that an end in between shows none.
            self.keep_away(folder)?;
            unmark(&user)?;
            changed.push(folder.to_owned());
        }
        Ok(changed)
    }

    /// Says of each name that the publisher has in `folder` that it is deleted, or opaque where the user has a
    /// folder of that name, which is what the folder's own mark said of them all.
    #[cfg(target_os = "linux")]
    fn keep_away(&self, folder: &Path) -> io::Result<()> {
        let image = self.image.join(folder);
        match fs::symlink_metadata(&image) {
            Ok(about) if about.is_dir() => {}
            Ok(_) => return Ok(()),
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(why) => return Err(why),
        }
        for entry in fs::read_dir(image)? {
            let entry = entry?;
            let user = self.user.join(folder).join(entry.file_name());
            match fs::symlink_metadata(&user) {
                Ok(about) if about.is_dir() && entry.file_type()?.is_dir() => mark(&user)?,
                Ok(_) => {}
                Err(why) if why.kind() == io::ErrorKind::NotFound => hide(&user)?,
                Err(why) => return Err(why),
            }
        }
        Ok(())
    }
}

/// The folders that `path` is in, the outermost first.
fn folders_of(path: &Path) -> impl Iterator<Item = &Path> {
    let mut folders: Vec<&Path> = path.ancestors().skip(1).collect();
    folders.retain(|folder| folder.parent().is_some());
    folders.into_iter().rev()
}

/// Whether this is how the overlay file system keeps that a file was deleted.
#[cfg(unix)]
fn is_deleted(about: &fs::Metadata) -> bool {
    std::os::unix::fs::FileTypeExt::is_char_device(&about.file_type())
}

#[cfg(not(unix))]
fn is_deleted(_about: &fs::Metadata) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn is_opaque(folder: &Path) -> bool {
    crate::carry::attribute(&crate::sys::c_path(folder), MARK).is_ok_and(|value| value == OPAQUE)
}

#[cfg(not(target_os = "linux"))]
fn is_opaque(_folder: &Path) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn mark(folder: &Path) -> io::Result<()> {
    let place = crate::sys::c_path(folder);
    let (value, length) = (OPAQUE.as_ptr().cast(), OPAQUE.len());
    // SAFETY: NUL-terminated strings, and a value of this length.
    match unsafe { libc::lsetxattr(place.as_ptr(), MARK.as_ptr(), value, length, 0) } {
        0 => Ok(()),
        _ => Err(crate::sys::fail(&format!("marking {}", folder.display()))),
    }
}

#[cfg(target_os = "linux")]
fn unmark(folder: &Path) -> io::Result<()> {
    let place = crate::sys::c_path(folder);
    // SAFETY: NUL-terminated strings.
    match unsafe { libc::lremovexattr(place.as_ptr(), MARK.as_ptr()) } {
        0 => Ok(()),
        _ => Err(crate::sys::fail(&format!("opening {}", folder.display()))),
    }
}

/// Has the layers above `path`'s show no file there, as the overlay file system says it.
#[cfg(target_os = "linux")]
pub fn hide(path: &Path) -> io::Result<()> {
    // SAFETY: a NUL-terminated path.
    match unsafe { libc::mknod(crate::sys::c_path(path).as_ptr(), libc::S_IFCHR, 0) } {
        0 => Ok(()),
        _ => Err(crate::sys::fail(&format!("hiding {}", path.display()))),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    const DRIVER: &str = "usr/share/vulkan/icd.d/dsl.json";

    /// The two layers in a folder of their own, where `usr/share` is the publisher's.
    fn layers(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("dsl-layers-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (user, image) = (base.join("user"), base.join("image"));
        fs::create_dir_all(image.join("usr/share")).unwrap();
        fs::create_dir_all(user.join("usr/share")).unwrap();
        (base, user, image)
    }

    fn is_hidden(path: PathBuf) -> bool {
        fs::symlink_metadata(path).is_ok_and(|about| is_deleted(&about))
    }

    #[test]
    fn l_fr4_an_added_file_is_seen_in_a_folder_that_a_package_made_before() {
        let (base, user, image) = layers("package");
        let layers = Layers {
            user: &user,
            image: &image,
        };
        fs::create_dir_all(user.join("usr/share/vulkan/icd.d")).unwrap();
        fs::write(user.join("usr/share/vulkan/icd.d/lvp.json"), "mesa").unwrap();
        mark(&user.join("usr/share/vulkan")).unwrap();
        let changed = layers.uncover(Path::new(DRIVER)).unwrap();
        assert_eq!(changed, [Path::new("usr/share/vulkan")]);
        assert!(!is_opaque(&user.join("usr/share/vulkan")));
        let kept = layers.read("usr/share/vulkan/icd.d/lvp.json");
        assert_eq!(kept.as_deref(), Some(&b"mesa"[..]));
        // The next start finds nothing to do.
        assert!(layers.uncover(Path::new(DRIVER)).unwrap().is_empty());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn l_fr4_what_the_user_deleted_stays_deleted_when_an_added_file_is_uncovered() {
        let (base, user, image) = layers("deleted");
        let layers = Layers {
            user: &user,
            image: &image,
        };
        for folder in ["icd.d", "layers"] {
            let folder = image.join("usr/share/vulkan").join(folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("old.json"), "").unwrap();
        }
        fs::write(image.join("usr/share/vulkan/own"), "publisher").unwrap();
        // The whole folder was deleted, and made again with some of it.
        fs::create_dir_all(user.join("usr/share/vulkan/icd.d")).unwrap();
        fs::write(user.join("usr/share/vulkan/own"), "user").unwrap();
        mark(&user.join("usr/share/vulkan")).unwrap();
        let old = ["icd.d/old.json", "layers/old.json"].map(|it| format!("usr/share/vulkan/{it}"));
        assert!(old.iter().all(|path| !layers.has(path)));

        let changed = layers.uncover(Path::new(DRIVER)).unwrap();
        assert_eq!(
            changed,
            ["usr/share/vulkan", "usr/share/vulkan/icd.d"].map(Path::new)
        );
        assert!(old.iter().all(|path| !layers.has(path)));
        assert!(is_hidden(user.join("usr/share/vulkan/layers")));
        assert!(is_hidden(user.join("usr/share/vulkan/icd.d/old.json")));
        let own = layers.read("usr/share/vulkan/own");
        assert_eq!(own.as_deref(), Some(&b"user"[..]));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn l_fr4_an_added_file_that_the_user_deleted_stays_away() {
        let (base, user, image) = layers("away");
        let layers = Layers {
            user: &user,
            image: &image,
        };
        // The file alone.
        fs::create_dir_all(user.join("usr/share/vulkan/icd.d")).unwrap();
        hide(&user.join(DRIVER)).unwrap();
        assert!(layers.uncover(Path::new(DRIVER)).unwrap().is_empty());
        assert!(is_hidden(user.join(DRIVER)) && !layers.has(DRIVER));
        // The folder with it.
        fs::remove_dir_all(user.join("usr/share/vulkan")).unwrap();
        hide(&user.join("usr/share/vulkan")).unwrap();
        assert!(layers.uncover(Path::new(DRIVER)).unwrap().is_empty());
        assert!(is_hidden(user.join("usr/share/vulkan")) && !layers.has(DRIVER));
        fs::remove_dir_all(base).unwrap();
    }
}
