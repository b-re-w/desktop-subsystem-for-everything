//! Downloads a publisher's image, and what DSL updates itself from, with the shared core's reading
//! of the web, in DSL's name and over https alone.

use std::io::{IsTerminal, Write};
use std::path::Path;

use dsx_api::web::{Policy, Web};

use crate::distros::Pin;

/// Reads an address, or a file, which only a build of DSL for a test names.
pub fn web() -> Web {
    Web::new(format!("DSL/{}", crate::versions::DSL)).with_policy(Policy {
        https_only: true,
        ..Policy::DOWNLOAD
    })
}

/// Downloads the image of `pin` to `to`, going on with what is there already. Whoever calls this
/// checks the image's sum.
pub fn fetch(pin: &Pin, to: &Path) -> Result<(), String> {
    let mut screen = std::io::stderr();
    // Only a person reads how far it is.
    let is_read = screen.is_terminal();
    let mut told = None;
    let result = web().resume(&pin.url, to, pin.download, &mut |have| {
        let percent = have.saturating_mul(100) / pin.download.max(1);
        if is_read && told != Some(percent) {
            told = Some(percent);
            let _ = write!(screen, "\rdsl: {percent}%");
        }
    });
    if told.is_some() {
        eprintln!();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::distros::{pin, Processor};
    use dsx_api::update::download::Fetch;

    #[test]
    fn l_fr17_what_dsl_downloads_comes_over_https_alone() {
        let mut out = Vec::new();
        let why = web().fetch("http://dsl.invalid/list", &mut out);
        assert!(why.unwrap_err().contains("not an https address"));
        let path = std::env::temp_dir().join(format!("dsl-plain-{}", std::process::id()));
        let mut pin = pin("ubuntu-24.04", Processor::X86_64).unwrap();
        pin.url = "http://dsl.invalid/image".into();
        assert!(fetch(&pin, &path).unwrap_err().contains("https"));
        assert!(!path.exists());
    }

    #[test]
    fn a_whole_download_is_not_fetched_again() {
        let path = std::env::temp_dir().join(format!("dsl-fetch-{}", std::process::id()));
        std::fs::write(&path, b"image").unwrap();
        let mut pin = pin("ubuntu-24.04", Processor::X86_64).unwrap();
        (pin.download, pin.url) = (5, "https://dsl.invalid/image".into());
        assert_eq!(fetch(&pin, &path), Ok(()));
        std::fs::remove_file(&path).unwrap();
    }
}
