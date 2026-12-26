//! Copies of programs of the folders the user opened, for the kernel to start them from
//! ([`dsw_view::copies`]).

use std::fs::File;
use std::io::{Error, Result};

use dsw_view::copies::{self, Disk};
use dsw_view::paths::join;
use dsw_view::told::Told;

use crate::files::{make_folders, new_file, open_to_look};
use crate::nt;

struct Inside<'a>(&'a Told);

impl Disk for Inside<'_> {
    fn source(&self, path: &str) -> Option<File> {
        // The host's program opens it, as it does whenever a program inside names it.
        File::open(path).ok()
    }

    fn copy(&self, at: &str) -> Option<File> {
        // SAFETY: a program is started long after the kernel's functions were taken.
        unsafe { open_to_look(&join(&self.0.copies, at)) }.ok()
    }

    fn make(&self, at: &str) -> Result<Option<File>> {
        let path = join(&self.0.copies, at);
        // SAFETY: as above.
        unsafe {
            make_folders(&self.0.copies, &path);
            match new_file(&path) {
                Ok(file) => Ok(Some(file)),
                Err(nt::SHARING_VIOLATION | nt::MAPPED_BY_A_PROGRAM) => Ok(None),
                Err(status) => Err(Error::other(format!("copying {path}: status {status:#x}"))),
            }
        }
    }
}

/// Where the kernel can start the program `path` from.
pub fn of_program(told: &Told, path: &str) -> Option<String> {
    let at = copies::program(&Inside(told), path).ok()?;
    Some(join(&told.copies, &at))
}

/// The folder that stands for `path` as the one a program starts in.
pub fn of_folder(told: &Told, path: &str) -> Option<String> {
    let there = std::fs::metadata(path).ok()?;
    if !there.is_dir() {
        return None;
    }
    let own = join(&told.copies, &copies::place(0, path));
    // SAFETY: as above. The path goes on, so that the last folder is made too.
    unsafe { make_folders(&told.copies, &format!(r"{own}\")) };
    Some(own)
}
