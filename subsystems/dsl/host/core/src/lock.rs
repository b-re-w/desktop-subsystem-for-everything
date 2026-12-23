//! A file that one process at a time holds. The host lets go of it when that process ends, however
//! it ends, so nothing is left behind that has to be cleaned up.

use std::fs::File;
use std::io;
use std::path::Path;

#[cfg_attr(windows, path = "lock.mingw.rs")]
#[cfg_attr(not(windows), path = "lock.native.rs")]
mod host;

/// Holds the file until this is dropped.
#[derive(Debug)]
pub struct Lock {
    file: File,
}

impl Lock {
    /// Holds the file at `path`, which is made if there is none. `None` when another process
    /// has it.
    pub fn take(path: &Path) -> io::Result<Option<Lock>> {
        Ok(host::take(path)?.map(|file| Lock { file }))
    }

    /// [`Lock::take`], sleeping while another process has it. The host wakes this one when that
    /// lets go.
    pub fn wait(path: &Path) -> io::Result<Lock> {
        host::wait(path).map(|file| Lock { file })
    }

    /// The open file. On Linux and macOS a program that is given it holds it too.
    pub fn file(&self) -> &File {
        &self.file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_held_once_at_a_time() {
        let path = std::env::temp_dir().join(format!("dsl-lock-{}", std::process::id()));
        let held = Lock::take(&path).unwrap();
        assert!(held.is_some());
        assert!(Lock::take(&path).unwrap().is_none());
        drop(held);
        assert!(Lock::take(&path).unwrap().is_some());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_wait_ends_when_the_holder_lets_go() {
        let path = std::env::temp_dir().join(format!("dsl-lock-wait-{}", std::process::id()));
        let held = Lock::take(&path).unwrap().unwrap();
        let (says, hears) = std::sync::mpsc::channel();
        let place = path.clone();
        let waiting = std::thread::spawn(move || {
            let held = Lock::wait(&place).unwrap();
            says.send(()).unwrap();
            drop(held);
        });
        assert!(hears.try_recv().is_err());
        drop(held);
        hears.recv().unwrap();
        waiting.join().unwrap();
        std::fs::remove_file(&path).unwrap();
    }
}
