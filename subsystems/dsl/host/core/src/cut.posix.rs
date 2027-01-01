//! Linux and macOS: the number of a process is another's once somebody was told of its end, so nobody is told
//! while it may be ended here.

use std::io;
use std::process::{Child, ExitStatus};
use std::sync::{Mutex, PoisonError};

/// The process's number, until its end is known.
pub struct Process(Mutex<Option<libc::pid_t>>);

impl Process {
    pub fn of(process: &Child) -> io::Result<Process> {
        let number = libc::pid_t::try_from(process.id()).map_err(io::Error::other)?;
        Ok(Process(Mutex::new(Some(number))))
    }

    pub fn end(&self) {
        if let Some(number) = *self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            // SAFETY: a child of this process that nobody has waited for.
            unsafe { libc::kill(number, libc::SIGKILL) };
        }
    }

    pub fn wait(&self, process: &mut Child) -> io::Result<ExitStatus> {
        loop {
            // SAFETY: zeros are a value of it, and the call writes it. The child stays to be waited for.
            let ended = unsafe {
                let mut told: libc::siginfo_t = std::mem::zeroed();
                let how = libc::WEXITED | libc::WNOWAIT;
                libc::waitid(libc::P_PID, process.id(), &mut told, how)
            };
            let why = io::Error::last_os_error();
            if ended == 0 {
                break;
            }
            if why.kind() != io::ErrorKind::Interrupted {
                return Err(why);
            }
        }
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
        process.wait()
    }
}
