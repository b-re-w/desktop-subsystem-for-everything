//! Ends the process of a kernel that does not answer, as the power cord of a computer does. What the guest
//! had not written to its disks by then is lost, so this is only for one that the user ends by force.

use std::io;
use std::process::{Child, ExitStatus};

#[cfg(windows)]
#[path = "cut.mingw.rs"]
mod host;
#[cfg(unix)]
#[path = "cut.posix.rs"]
mod host;

/// The way to end one process, from any thread, for as long as somebody waits for it.
pub struct Cut(host::Process);

impl Cut {
    pub fn of(process: &Child) -> io::Result<Cut> {
        host::Process::of(process).map(Cut)
    }

    /// Ends the process, if it has not ended.
    pub fn now(&self) {
        self.0.end();
    }

    /// Waits for the end of `process`, which this is of.
    pub fn wait(&self, process: &mut Child) -> io::Result<ExitStatus> {
        self.0.wait(process)
    }
}

/// Whether the kernel says with `line` that one of its processors does not go on. Its process looks at them by
/// itself and says so again for as long as that lasts.
pub fn stands_still(line: &str) -> bool {
    line.starts_with("hosted: a processor stands still: ")
        || (line.strip_prefix("hosted: processor ")).is_some_and(|rest| {
            rest.trim_start_matches(|c: char| c.is_ascii_digit())
                .starts_with("'s thread: ")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn l_fr13_a_process_that_takes_no_word_is_ended() {
        // A program that waits for an input that does not end.
        let program = if cfg!(windows) { "sort" } else { "cat" };
        let mut process = (Command::new(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::null()))
        .spawn()
        .unwrap();
        // Kept open: whoever waits for a child closes the input it holds.
        let input = process.stdin.take();
        let cut = Cut::of(&process).unwrap();
        std::thread::scope(|scope| {
            let ended = scope.spawn(|| cut.wait(&mut process).unwrap());
            cut.now();
            assert!(!ended.join().unwrap().success());
        });
        // It has ended, and nobody else has its number.
        cut.now();
        drop(input);
    }

    #[test]
    fn l_fr13_a_kernel_that_stands_still_is_known_by_its_word() {
        assert!(stands_still(
            "hosted: a processor stands still: 3 waits 10 s for the host process 7 of a guest process"
        ));
        assert!(stands_still(
            "hosted: processor 15's thread: it is in the host at 0x7ffd0c55a064; it runs no guest thread"
        ));
        assert!(!stands_still("hosted: processor 15 begins"));
        assert!(!stands_still("hosted: the kernel is in the host process"));
    }
}
