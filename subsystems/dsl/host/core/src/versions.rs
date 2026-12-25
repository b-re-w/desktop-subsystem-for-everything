//! Which DSL, which kernel and which distributions are installed. Saying it starts nothing.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::distros::display_name;
use crate::{install, layout};

/// The version of this DSL.
pub const DSL: &str = match option_env!("DSL_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// Says all of them.
pub fn print(state: &Path) -> Result<(), String> {
    println!("DSL {DSL}");
    for id in install::read_installed(state).ids() {
        println!("{id} {}", display_name(id));
    }
    println!("kernel {}", kernel()?);
    Ok(())
}

/// The version of the kernel beside this program.
fn kernel() -> Result<String, String> {
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    let image = layout::kernel_image(own.parent().ok_or("this program is in no folder")?);
    File::open(&image)
        .and_then(kernel_in)
        .map_err(|why| format!("{}: {why}", image.display()))?
        .ok_or_else(|| format!("{} is not a kernel", image.display()))
}

/// The version in what a kernel says first as it starts: "Linux version 6.6.1 (...".
fn kernel_in(mut image: impl Read) -> std::io::Result<Option<String>> {
    const SAYS: &[u8] = b"Linux version ";
    /// Longer than the words and any version after them.
    const KEPT: usize = 128;
    let mut bytes = vec![0; KEPT + (1 << 20)];
    let mut have = 0;
    loop {
        let read = image.read(&mut bytes[have..])?;
        have += read;
        let mut from = 0;
        while let Some(at) = find(&bytes[from..have], SAYS) {
            let version = from + at + SAYS.len();
            let rest = &bytes[version..have.min(version + KEPT - SAYS.len())];
            // A number follows the words, and not the pattern of /proc/version.
            if rest.first().is_some_and(u8::is_ascii_digit) {
                if let Some(end) = rest.iter().position(|byte| *byte == b' ') {
                    return Ok(Some(String::from_utf8_lossy(&rest[..end]).into_owned()));
                }
            }
            from = version;
        }
        if read == 0 {
            return Ok(None);
        }
        // Words that are cut in two are whole with what comes next.
        let kept = have.min(KEPT);
        bytes.copy_within(have - kept..have, 0);
        have = kept;
    }
}

fn find(bytes: &[u8], what: &[u8]) -> Option<usize> {
    bytes.windows(what.len()).position(|part| part == what)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives its bytes a few at a time.
    struct Slowly<'a>(&'a [u8], usize);

    impl Read for Slowly<'_> {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let most = into.len().min(self.1);
            self.0.read(&mut into[..most])
        }
    }

    #[test]
    fn l_fr17_the_kernels_version_is_read_from_its_file() {
        let mut image = vec![0; 3000];
        image.extend_from_slice(b"Linux version %s (dsl@build)\0");
        image.extend_from_slice(&[7; 1000]);
        image.extend_from_slice(b"Linux version 6.18.2-dsl (dsl@build) #1 SMP\0");
        image.extend_from_slice(&[0; 500]);
        for part in [1, 100, 1 << 20] {
            let found = kernel_in(Slowly(&image, part)).unwrap();
            assert_eq!(found.as_deref(), Some("6.18.2-dsl"), "{part} at a time");
        }
        assert_eq!(kernel_in(&image[..3500]).unwrap(), None);
    }
}
