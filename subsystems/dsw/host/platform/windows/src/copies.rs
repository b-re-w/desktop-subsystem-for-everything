//! The folder of one run for copies of programs that are in folders the user opened
//! ([`dsw_view::copies`]). The first program of a run is copied here, and what it starts by the
//! library inside.

use std::fs::{self, File};
use std::io::{Error, Result as IoResult};
use std::path::Path;

use dsw_view::copies::{place, program, Disk};
use dsw_view::paths::join;
use dsw_view::told::Told;

use crate::offered::{read, Folder, Offered};
use crate::store::container_folder;

/// The name of the folder of all runs, in the folder of the app's container.
const RUNS: &str = "R";

pub struct Copies {
    path: String,
    /// Open for as long as the run goes on: nobody moves the folder or one above it until then.
    folder: Option<Folder>,
    offered: Vec<Offered>,
}

impl Copies {
    /// Makes the folder for the run called `run`, and removes those of runs that were cut off.
    pub fn new(told: &Told, run: &str) -> Result<Copies, String> {
        let (all, own) = container_folder(told)?;
        let runs = join(own, RUNS);
        all.make_all(&runs)?;
        let runs_path = join(&told.profile, RUNS);
        for entry in fs::read_dir(&runs_path).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // One of a run that goes on is held there.
            if let Ok(folder) = all.held(&join(&runs, &name)) {
                empty(&join(&runs_path, &name), folder);
            }
        }
        let below = join(&runs, run);
        all.make(&below)?;
        Ok(Copies {
            path: join(&runs_path, run),
            folder: Some(all.held(&below)?),
            offered: Offered::open(&told.folders)?,
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Where the kernel can start the program `path` from.
    pub fn of_program(&self, path: &str) -> Result<String, String> {
        let at = program(self, path).map_err(|why| format!("starting {path}: {why}"))?;
        Ok(join(&self.path, &at))
    }

    /// The folder that stands for `path` as the one a program starts in.
    pub fn of_folder(&self, path: &str) -> Result<String, String> {
        let at = place(0, path);
        if let Some(folder) = &self.folder {
            folder.make_all(&at)?;
        }
        Ok(join(&self.path, &at))
    }
}

impl Disk for Copies {
    fn source(&self, path: &str) -> Option<File> {
        read(&self.offered, path)
    }

    fn copy(&self, at: &str) -> Option<File> {
        self.folder.as_ref()?.look(at)
    }

    fn make(&self, at: &str) -> IoResult<Option<File>> {
        let Some(folder) = &self.folder else {
            return Ok(None);
        };
        let above = at.rsplit_once('\\').map_or("", |(above, _)| above);
        folder.make_all(above).map_err(Error::other)?;
        folder
            .new_file(at)
            .map_err(|status| Error::other(format!("copying it: status {status:#x}")))
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        if let Some(folder) = self.folder.take() {
            empty(&self.path, folder);
        }
        // The host removes no folder that has something in it.
        if let Some(runs) = Path::new(&self.path).parent() {
            let _ = fs::remove_dir(runs);
        }
    }
}

/// Removes the folder `path`, which `folder` holds in its place while what is in it is removed. What
/// cannot be removed yet is removed by the app's next run or with the app.
fn empty(path: &str, folder: Folder) {
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        // A link among them is removed, and not what it leads to.
        let path = entry.path();
        let _ = fs::remove_dir_all(&path).or_else(|_| fs::remove_file(&path));
    }
    drop(folder);
    let _ = fs::remove_dir(path);
}
