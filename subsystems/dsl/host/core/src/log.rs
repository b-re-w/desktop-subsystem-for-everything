//! Has what a program without a terminal says go to a bounded log.

use std::fs::File;
use std::io;
use std::path::Path;

use dsx_base::log_file::{rotate_if_large, LogThread, RotatingLog};

#[cfg(windows)]
#[path = "log.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "log.native.rs"]
mod host;

/// The log of a run that starts, at `path`. What the run before said is moved beside it
/// ([`dsx_base::log_file::old_copy_path`]), so that why it crashed can still be read once DSL is
/// started again.
fn open(path: &Path) -> io::Result<RotatingLog> {
    // One that another program holds stays where it is, and this run is written after it.
    let _ = rotate_if_large(path, 0);
    RotatingLog::open(path)
}

/// Has this process's output and errors, and those of the programs it starts, go to the log at
/// `path`, which stays bounded however long the run is. Whoever writes never waits for the file.
///
/// They go through a pipe, whose last lines are in the file once what this returns is dropped.
/// Should this process crash, what its kernel says from then on is in no log.
pub fn say_to(path: &Path) -> io::Result<UntilWritten> {
    let mut log = open(path)?;
    let (reader, writer) = host::pipe()?;
    let thread = LogThread::start(reader, move |bytes| {
        let _ = log.write(bytes);
    })?;
    let end = writer.try_clone()?;
    host::say_to(writer)?;
    Ok(UntilWritten(Some((thread, end))))
}

/// Has this process's output and errors go to the end of the log at `path`, which another program
/// began with [`say_to`]. For one that says little there: nothing keeps the log bounded for it.
pub fn say_beside(path: &Path) -> io::Result<()> {
    host::say_to(File::options().append(true).create(true).open(path)?)
}

/// Has the log hold all that was said, when it is dropped: for the end of the program. What is
/// said after that goes nowhere. It has the log's thread, and an end of the pipe that one reads.
#[must_use]
pub struct UntilWritten(Option<(LogThread, File)>);

impl Drop for UntilWritten {
    fn drop(&mut self) {
        if let Some((thread, mut pipe)) = self.0.take() {
            let _ = File::options()
                .write(true)
                .open(host::NOWHERE)
                .and_then(host::say_to);
            thread.finish(&mut pipe);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_base::log_file::old_copy_path;

    #[test]
    fn x_nfr7_what_a_run_said_before_it_crashed_is_there_after_the_next_start() {
        let folder = std::env::temp_dir().join(format!("dsl-log-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("dsl.log");
        let run = |said: &str| open(&path).unwrap().write(said.as_bytes()).unwrap();
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        run("Kernel panic");
        assert!(!old_copy_path(&path).exists(), "there was no run before");
        run("the second");
        assert_eq!(read(&old_copy_path(&path)), "Kernel panic");
        assert_eq!(read(&path), "the second", "the log is of this run alone");
        // Two runs are kept, not each one there was.
        run("the third");
        assert_eq!(read(&old_copy_path(&path)), "the second");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
