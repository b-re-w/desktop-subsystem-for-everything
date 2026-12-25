//! Has what a program without a terminal says go to a file.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use dsx_base::log_file::rotate_if_large;

#[cfg(windows)]
#[path = "log.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "log.native.rs"]
mod host;

/// The log of a run that starts, at `path`. What the run before said is moved beside it
/// ([`dsx_base::log_file::old_copy_path`]), so that why it crashed can still be read once DSL is
/// started again.
pub fn open(path: &Path) -> io::Result<File> {
    // One that another program holds stays where it is, and this run is written after it.
    let _ = rotate_if_large(path, 0);
    OpenOptions::new().create(true).append(true).open(path)
}

/// Has this process's output and errors, and those of the programs it starts, go to `file`.
pub fn say_to(file: File) -> io::Result<()> {
    host::say_to(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_base::log_file::old_copy_path;
    use std::io::Write;

    #[test]
    fn x_nfr7_what_a_run_said_before_it_crashed_is_there_after_the_next_start() {
        let folder = std::env::temp_dir().join(format!("dsl-log-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("dsl.log");
        let run = |said: &str| open(&path).unwrap().write_all(said.as_bytes()).unwrap();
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
