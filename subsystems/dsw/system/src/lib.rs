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

pub mod folder;
#[cfg(windows)]
#[path = "here.mingw.rs"]
pub mod here;
pub mod own;
pub mod source;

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
