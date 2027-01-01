//! DSL beside WSL: both can be installed, and DSL never touches what is WSL's.
//!
//! DSL keeps nothing in WSL's places: not `%USERPROFILE%\.wslconfig` or `.wslgconfig`, not WSL's
//! registry key of distributions (`Lxss`), not the WSL distributions' own folders, and it never
//! runs `wsl.exe`. Its own names (its programs, its pipes and its folders)
//! are apart from WSL's, so neither can take the other's. Every path DSL writes goes through
//! [`may_write`].

use std::path::Path;

/// Names that are WSL's, as file and folder names and registry keys. DSL's own never equal them.
pub const WSL_NAMES: &[&str] = &[
    ".wslconfig",
    ".wslgconfig",
    "lxss",
    "wsl",
    "wsl.exe",
    "wslg",
    "wslservice",
    "wslhost.exe",
    "wslrelay.exe",
    "microsoft-windows-subsystem-linux",
    "canonicalgrouplimited.ubuntu",
];

/// Whether DSL may write at this path: never in a place of WSL's.
pub fn may_write(path: &Path) -> bool {
    !path.components().any(|part| {
        let part = part.as_os_str().to_string_lossy().to_ascii_lowercase();
        WSL_NAMES
            .iter()
            .any(|name| part == *name || part.starts_with(&format!("{name}_")))
            || part.starts_with("canonicalgrouplimited.")
    })
}

/// The names DSL uses for itself on the host.
pub const DSL_NAMES: &[&str] = &[
    "dsl.exe",
    "dsl",
    "dsl-hostd.exe",
    "dsl-hostd",
    "dsl-open.exe",
    "dsl-open",
    "dsl-wm.exe",
    "dsl-wm",
    "dsl-app-window.exe",
    "dsl-app-window",
    "dsl-approve.exe",
    "dsl-approve",
    crate::kernel::GUEST_NAME,
];

#[cfg(test)]
mod tests {
    use super::*;

    // Only Windows has WSL, and only there are these the parts of a path.
    #[cfg(windows)]
    #[test]
    fn l_fr7_wsl_places_are_never_written() {
        for path in [
            r"C:\Users\me\.wslconfig",
            r"C:\Users\me\AppData\Local\Packages\CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc\LocalState\ext4.vhdx",
            r"C:\Users\me\AppData\Local\lxss\rootfs",
            r"C:\Program Files\WSL\wsl.exe",
        ] {
            assert!(!may_write(Path::new(path)), "{path}");
        }
        assert!(may_write(Path::new(
            r"C:\Users\me\AppData\Local\DSL\ubuntu-26.04"
        )));
    }

    #[test]
    fn l_fr7_dsl_names_are_its_own() {
        for name in DSL_NAMES {
            let lower = name.to_ascii_lowercase();
            assert!(!WSL_NAMES.contains(&lower.as_str()), "{name}");
        }
    }
}
