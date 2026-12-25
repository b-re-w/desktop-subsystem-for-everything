//! Copies of programs that are in a folder the user opened to the app.
//!
//! The host loads a program, and the libraries it names, before any code of ours runs in the new
//! process, and it asks the kernel for them, which lets the app into its own folder alone. So
//! those few files are copied into a folder of this run, and the program is started there. From
//! then on every path in that folder stands for the one it was copied from ([`Told::seen`]), so
//! everything else the program reads and writes is where the program was.

use std::fs::File;
use std::io::{Error, ErrorKind, Result};

use crate::image::loaded_with;
use crate::paths::join;
#[cfg(doc)]
use crate::told::Told;

/// The files on both sides. A copy is named by its path below the folder of this run.
pub trait Disk {
    /// The file at `path`, as the app sees it; `None` when it is not there.
    fn source(&self, path: &str) -> Option<File>;
    /// The copy `at`, to look at.
    fn copy(&self, at: &str) -> Option<File>;
    /// The copy `at`, empty, to write it, and to nobody else while it is written. `None` when a
    /// program that runs has it.
    fn make(&self, at: &str) -> Result<Option<File>>;
}

/// More programs than run at once from copies that differ.
const MOST: u32 = 1024;

/// The folder `path` in the set of copies `number`.
pub fn place(number: u32, path: &str) -> String {
    join(&number.to_string(), &path.replacen(':', "", 1))
}

/// Has copies of the program `path` and what it is loaded with, and gives that of the program.
/// Copies made before are taken when they are the same. When they are not, since the app changed
/// itself, and an older one of it runs, there is another set.
pub fn program(disk: &impl Disk, path: &str) -> Result<String> {
    let (folder, name) = path
        .rsplit_once('\\')
        .ok_or_else(|| Error::from(ErrorKind::NotFound))?;
    let files = loaded_with(name, |name| disk.source(&join(folder, name)));
    for number in 0..MOST {
        let copies = place(number, folder);
        // One that was there when the set was made, and is no more, would still be loaded.
        let has = |name: &String| disk.copy(&join(&copies, name)).is_some();
        if files.missing.iter().any(has) {
            continue;
        }
        let mut is_whole = true;
        for name in &files.there {
            is_whole = is_whole && fresh(disk, &join(folder, name), &join(&copies, name))?;
        }
        if is_whole {
            return Ok(join(&copies, name));
        }
    }
    Err(Error::other("too many programs of the app differ"))
}

/// Has the copy `at` be the same as `path`. `false` when it differs and cannot be written.
fn fresh(disk: &impl Disk, path: &str, at: &str) -> Result<bool> {
    let missing = || Error::from(ErrorKind::NotFound);
    let mut source = disk.source(path).ok_or_else(missing)?;
    let known = source.metadata()?;
    let (length, changed) = (known.len(), known.modified()?);
    if let Some(copy) = disk.copy(at) {
        let copy = copy.metadata()?;
        if copy.len() == length && copy.modified()? == changed {
            return Ok(true);
        }
    }
    let Some(mut copy) = disk.make(at)? else {
        return Ok(false);
    };
    std::io::copy(&mut source, &mut copy)?;
    // The last thing: until then nobody takes it for the whole file.
    copy.set_modified(changed)?;
    Ok(true)
}
