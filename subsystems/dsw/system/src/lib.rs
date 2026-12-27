//! Where the files of the guest's system come from.
//!
//! On a Windows computer whose own system is a release that DSW starts, the guest uses that system's files
//! where they are. Nothing is downloaded and nothing is copied. On every other computer the user gets the
//! system's image from its maker. Which of the two it is, is decided here and nowhere else.
//!
//! - [`source`]: which one, for the facts of a computer.
//! - `here` (Windows): the facts of this computer.
//! - [`own`]: the files of this computer's own system, as a guest may have them.
//! - [`folder`]: files of a system in a folder.
//! - [`image`]: files of a system in the image that its maker gives.
//! - [`sums`]: whether an image is the maker's.
//! - [`kept`]: which image the user gave.

pub mod folder;
#[cfg(windows)]
#[path = "here.mingw.rs"]
pub mod here;
pub mod image;
pub mod kept;
pub mod own;
pub mod source;
pub mod sums;

use std::path::Path;

/// What this computer is, as [`source::choose`] asks for it.
pub fn facts() -> source::Facts {
    #[cfg(windows)]
    {
        here::facts()
    }
    #[cfg(not(windows))]
    {
        source::Facts {
            windows: None,
            processor: std::env::consts::ARCH.to_owned(),
        }
    }
}

/// The files of the guest's system on this computer, and what they are in words.
pub fn files() -> Result<(Box<dyn dsw_nt::linked::Files>, String), String> {
    match source::choose(&facts())? {
        source::Source::Host { folder, release } => {
            let said = format!(
                "this computer's own files in {}: {} (build {})",
                folder.display(),
                release.name,
                release.build
            );
            Ok((Box::new(own::Own { folder, release }), said))
        }
        source::Source::Image { why } => {
            let kept = kept::Kept::read(&kept::folder()?)?;
            let kept = kept.ok_or_else(|| {
                format!(
                    "an image of the system is needed: {why}. `dsw system get` says how to get it"
                )
            })?;
            in_image(&kept.image, &kept.edition)
        }
    }
}

/// The files of the system at `path`, for whoever tries one: its folder, or an image of it.
pub fn named(path: &Path) -> Result<(Box<dyn dsw_nt::linked::Files>, String), String> {
    if path.is_file() {
        return in_image(path, kept::EDITION);
    }
    let folder = folder::Installed(path.to_owned());
    Ok((Box::new(folder), path.display().to_string()))
}

fn in_image(
    path: &Path,
    edition: &str,
) -> Result<(Box<dyn dsw_nt::linked::Files>, String), String> {
    let system = image::Image::open(path).and_then(|image| image.system(edition));
    let system = system.map_err(|why| format!("{}: {why}", path.display()))?;
    Ok((Box::new(system), format!("{edition} of {}", path.display())))
}
