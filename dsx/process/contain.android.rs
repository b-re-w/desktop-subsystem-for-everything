//! The container on Android: the sandbox that the host has every app in.
//!
//! An app cannot make a container of its own. Android's kernel is built without user and PID namespaces, its control
//! groups are closed to apps, and nothing of an app has a privilege. Each app is in one from its first instruction on
//! instead, and so is every program it starts, which cannot leave it:
//!
//! - **A user of its own.** The files of other apps and the user's are refused it, but for those the user opened to it.
//! - **A SELinux domain and categories of its own**, which hold the same again and close the device's nodes, its
//!   control groups and the other apps' processes.
//! - **Android's seccomp filter**, which ends a program at a call that is not on its list ([`dsx_syscall::pass`]).
//!
//! So a program in this container is as far from the host as on Linux, and not as far from the app that started it: both
//! are the same user, and may reach the same files. Who is let into what is kept and checked here all the same, and
//! nothing outside the app can be let in.
//!
//! No rule of Android's keeps an app from a service that listens at localhost, which another app's may be. The kernel's
//! process asks before each connection of the guest's instead, as on macOS ([`KEEPS`]).

use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};

/// What a container may do in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Right {
    None,
    Read,
    Connect,
    Write,
}

/// Programs inside see the app's own files where they are.
pub const OWN_FILES: bool = false;
/// No app is given the node of a device whose driver takes programs' memory by its address.
pub const KERNEL_MEMORY: Option<&str> = None;
/// What the kernel's process keeps the guest from of the host itself, in a container or not.
pub const KEEPS: Option<dsx_kernel::guard::Keeps> = Some(dsx_kernel::guard::Keeps::Everything(
    dsx_kernel::networks::own_addresses,
));

/// The environment's word to a program started in a container that it is.
const INSIDE: &str = "DSX_CONTAINED";

/// Whether this process was started in a container, or by a program that was.
pub(crate) fn contained() -> bool {
    std::env::var_os(INSIDE).is_some()
}

fn locked<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(|held| held.into_inner())
}

pub(crate) struct Container {
    folders: Mutex<Vec<(PathBuf, Right)>>,
}

impl Container {
    pub(crate) fn open(_name: &str) -> Result<Self> {
        Ok(Self {
            folders: Mutex::default(),
        })
    }

    /// An app is one user's, and starts nothing as another.
    pub(crate) fn open_for(name: &str, user: &str) -> Result<Self> {
        if Self::identity(name)? != user {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Self::open(name)
    }

    /// The sandbox is the app's, and goes with it: there is nothing to forget.
    pub(crate) fn remove(_name: &str) -> Result<()> {
        Ok(())
    }

    pub(crate) fn leave(&self, name: &str) -> Result<()> {
        Self::remove(name)
    }

    pub(crate) fn dismiss(&self, folder: &Path) -> Result<()> {
        self.expel(folder)
    }

    pub(crate) fn expel(&self, folder: &Path) -> Result<()> {
        self.admit(folder, Right::None)
    }

    /// What the host sees a program inside as: the app's user.
    pub(crate) fn identity(_name: &str) -> Result<String> {
        // SAFETY: a plain call that cannot fail.
        Ok(unsafe { libc::getuid() }.to_string())
    }

    /// A folder that Android refuses the app cannot be let in, and that is said here rather than by a guest.
    pub(crate) fn admit(&self, folder: &Path, right: Right) -> Result<()> {
        let folder = std::fs::canonicalize(folder)?;
        let asks = match right {
            Right::None => None,
            Right::Read | Right::Connect => Some(libc::R_OK | libc::X_OK),
            Right::Write => Some(libc::R_OK | libc::W_OK | libc::X_OK),
        };
        if let Some(asks) = asks.filter(|_| folder.is_dir()) {
            let name = std::ffi::CString::new(folder.as_os_str().as_encoded_bytes())?;
            // SAFETY: a name that ends in a zero byte.
            if unsafe { libc::access(name.as_ptr(), asks) } != 0 {
                let why = Error::last_os_error();
                return Err(Error::new(
                    why.kind(),
                    format!(
                        "Android does not let the app into {}: {why}",
                        folder.display()
                    ),
                ));
            }
        }
        let mut folders = locked(&self.folders);
        folders.retain(|(known, _)| *known != folder);
        if right != Right::None {
            folders.push((folder, right));
        }
        Ok(())
    }

    /// The folders below `above` are the app's too, whenever they come.
    pub(crate) fn comes_and_goes(&self, above: &Path) -> Result<()> {
        std::fs::canonicalize(above).map(drop)
    }

    pub(crate) fn let_in_now(&self, folder: &Path) -> Result<()> {
        self.admit(folder, Right::Write)
    }

    pub(crate) fn let_out_now(&self, folder: &Path) -> Result<()> {
        self.admit(folder, Right::None)
    }

    /// The kernel's process may look into its guests here as the program outside may: nobody has to do it for it.
    pub(crate) fn guests_run(&self, program: &Path) -> Result<()> {
        std::fs::metadata(program).map(drop)
    }

    pub(crate) fn admit_connecting(&self, place: &Path) -> Result<()> {
        let folder = place.parent().ok_or(ErrorKind::InvalidInput)?;
        self.admit(folder, Right::Connect)
    }

    pub(crate) fn start(
        &self,
        program: &Path,
        arguments: &[&str],
        io: Option<(&File, &File)>,
    ) -> Result<Contained> {
        let mut command = Command::new(program);
        command.args(arguments).env(INSIDE, "1");
        if let Some((input, output)) = io {
            command
                .stdin(Stdio::from(input.try_clone()?))
                .stdout(Stdio::from(output.try_clone()?))
                .stderr(Stdio::from(output.try_clone()?));
        }
        // SAFETY: a plain call.
        let starter = unsafe { libc::getpid() };
        let ends_with_starter = move || {
            // SAFETY: plain calls, which the copy of a program with threads may make.
            unsafe {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(Error::last_os_error());
                }
                // It may have ended before the host was told.
                if libc::getppid() != starter {
                    return Err(ErrorKind::BrokenPipe.into());
                }
            }
            Ok(())
        };
        // SAFETY: it makes plain calls alone, and takes no lock nor memory.
        unsafe { command.pre_exec(ends_with_starter) };
        let child = command.spawn().map_err(|why| not_started(program, why))?;
        Ok(Contained {
            id: child.id(),
            child: Mutex::new(child),
        })
    }
}

/// Android runs a program of an app only from the folder that the installer put the app's libraries in, whoever wrote
/// it elsewhere, and says of any other only that it is denied.
fn not_started(program: &Path, why: Error) -> Error {
    if why.kind() != ErrorKind::PermissionDenied {
        return why;
    }
    Error::new(
        why.kind(),
        format!(
            "{}: {why}: Android runs an app's program only from the app's folder of native libraries \
             (nativeLibraryDir), where the installer puts what is packed as lib/<abi>/lib*.so",
            program.display()
        ),
    )
}

/// A program running inside the container.
pub(crate) struct Contained {
    id: u32,
    child: Mutex<Child>,
}

impl Contained {
    pub(crate) fn wait(&self) -> Result<u32> {
        // It is not waited for with the lock held: whoever ends it takes that too.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is this frame's own, and the child's number is its own until it is waited for below.
        while unsafe {
            libc::waitid(
                libc::P_PID,
                self.id,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        } != 0
        {
            let why = Error::last_os_error();
            match why.raw_os_error() {
                Some(libc::EINTR) => {}
                // Somebody else waited for it below.
                Some(libc::ECHILD) => break,
                _ => return Err(why),
            }
        }
        let status = locked(&self.child).wait()?;
        // A program ended by a signal ends with 128 and the signal, as a shell says it.
        Ok(match (status.code(), status.signal()) {
            (Some(code), _) => code as u32,
            (None, signal) => 128 + signal.unwrap_or_default() as u32,
        })
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn end(&self) -> Result<()> {
        // It does nothing for one that has ended and was waited for.
        locked(&self.child).kill()
    }

    /// The program runs as this one does.
    pub(crate) fn as_its_user<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        work()
    }
}

impl Drop for Contained {
    fn drop(&mut self) {
        let _ = self.end();
        let _ = self.wait();
    }
}
