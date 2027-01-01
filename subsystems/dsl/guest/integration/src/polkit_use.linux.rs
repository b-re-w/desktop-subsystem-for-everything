//! Hears of each program of a distribution that is about to use polkit, before it can.
//!
//! Whoever asks polkit for something goes by its library. The kernel tells this of every open of that one file
//! and has the program wait for the answer, which comes once somebody is there to ask the user ([`crate::agent`]).
//! Nothing runs for it before, and no other file is looked at. Once this goes, the kernel lets everybody on.

use std::ffi::CString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

use crate::approval::SOCKET;
use crate::root::{path_of, Root};

/// The library's name, and the folders that distributions have it in.
const LIBRARY: &str = "libpolkit-gobject-1.so.0";
const FOLDERS: [&str; 4] = [
    "/usr/lib/x86_64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/usr/lib64",
    "/usr/lib",
];

/// polkit's own programs, which this would have wait for themselves.
const OWN: [&str; 2] = ["polkitd", "polkit-agent-helper-1"];

/// A program that the kernel holds, by the file it is about to open.
#[derive(Debug)]
struct Held {
    file: OwnedFd,
    /// Says something once the program may go on.
    agent: UnixStream,
}

/// The uses of polkit in one distribution.
#[derive(Debug)]
pub struct Uses {
    uses: OwnedFd,
    /// A package may replace the library, whose file is another one then.
    changes: OwnedFd,
    held: Vec<Held>,
}

fn made(result: libc::c_int) -> io::Result<OwnedFd> {
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just made, and nobody else's.
    Ok(unsafe { OwnedFd::from_raw_fd(result) })
}

impl Uses {
    pub fn of(root: &Root) -> io::Result<Uses> {
        let flags = libc::FAN_CLASS_CONTENT | libc::FAN_CLOEXEC | libc::FAN_NONBLOCK;
        let opened = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_LARGEFILE;
        // SAFETY: no pointers in either.
        let (uses, changes) = unsafe {
            (
                libc::fanotify_init(flags, opened as libc::c_uint),
                libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK),
            )
        };
        let uses = Uses {
            uses: made(uses)?,
            changes: made(changes)?,
            held: Vec::new(),
        };
        for folder in FOLDERS {
            let Ok(folder) = root.at(folder, libc::O_PATH | libc::O_DIRECTORY) else {
                continue;
            };
            let path = CString::new(path_of(&folder))?;
            let mask = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_ONLYDIR;
            // SAFETY: a NUL-terminated path that outlives the call.
            unsafe { libc::inotify_add_watch(uses.changes.as_raw_fd(), path.as_ptr(), mask) };
        }
        uses.look(root)?;
        Ok(uses)
    }

    /// Has the kernel tell of the library as it is now.
    fn look(&self, root: &Root) -> io::Result<()> {
        for folder in FOLDERS {
            let Ok(library) = root.at(&format!("{folder}/{LIBRARY}"), libc::O_PATH) else {
                continue;
            };
            let path = CString::new(path_of(&library))?;
            // SAFETY: a NUL-terminated path that outlives the call.
            let marked = unsafe {
                libc::fanotify_mark(
                    self.uses.as_raw_fd(),
                    libc::FAN_MARK_ADD,
                    libc::FAN_OPEN_PERM,
                    libc::AT_FDCWD,
                    path.as_ptr(),
                )
            };
            if marked != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// What can be read once there is something for [`Uses::go_on`].
    pub fn fds(&self) -> impl Iterator<Item = RawFd> + '_ {
        let own = [self.uses.as_raw_fd(), self.changes.as_raw_fd()];
        own.into_iter()
            .chain(self.held.iter().map(|one| one.agent.as_raw_fd()))
    }

    /// Does what there is to do, and waits for nothing. `systemd` is the distribution's first process.
    pub fn go_on(&mut self, root: &Root, systemd: i32) {
        for one in std::mem::take(&mut self.held) {
            match (&one.agent).read(&mut [0]) {
                Err(why) if why.kind() == io::ErrorKind::WouldBlock => self.held.push(one),
                // Somebody asks now, or nobody can.
                _ => self.let_on(&one.file),
            }
        }
        if self.library_changed() {
            if let Err(why) = self.look(root) {
                eprintln!("dsl-init: nobody asks for polkit's new library: {why}");
            }
        }
        let mut buffer = [0u8; 4096];
        // SAFETY: a buffer of this length.
        let read = unsafe {
            libc::read(
                self.uses.as_raw_fd(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        let mut left = &buffer[..usize::try_from(read).unwrap_or(0)];
        while let Some((file, process, rest)) = event(left) {
            left = rest;
            if file < 0 {
                // The kernel could not say all, and let on whoever that was about.
                continue;
            }
            // SAFETY: the kernel made it in this process for whoever reads the event.
            let file = unsafe { OwnedFd::from_raw_fd(file) };
            match asks(process, systemd) {
                Some(agent) => self.held.push(Held { file, agent }),
                None => self.let_on(&file),
            }
        }
    }

    fn let_on(&self, file: &OwnedFd) {
        let answer = [
            file.as_raw_fd().to_ne_bytes(),
            libc::FAN_ALLOW.to_ne_bytes(),
        ]
        .concat();
        // SAFETY: bytes of this length, as `struct fanotify_response` has them.
        unsafe { libc::write(self.uses.as_raw_fd(), answer.as_ptr().cast(), answer.len()) };
    }

    fn library_changed(&self) -> bool {
        let (mut changed, mut buffer) = (false, [0u8; 4096]);
        loop {
            // SAFETY: a buffer of this length.
            let read = unsafe {
                libc::read(
                    self.changes.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            };
            let Ok(read @ 1..) = usize::try_from(read) else {
                return changed;
            };
            let name = LIBRARY.as_bytes();
            changed |= buffer[..read].windows(name.len()).any(|part| part == name);
        }
    }
}

/// The file and the process of the first event in `bytes`, and what follows it.
fn event(bytes: &[u8]) -> Option<(RawFd, i32, &[u8])> {
    const HEAD: usize = 24;
    let word = |at: usize| -> [u8; 4] { bytes[at..at + 4].try_into().expect("4 bytes") };
    if bytes.len() < HEAD {
        return None;
    }
    let length = (u32::from_ne_bytes(word(0)) as usize).clamp(HEAD, bytes.len());
    let (file, process) = (i32::from_ne_bytes(word(16)), i32::from_ne_bytes(word(20)));
    Some((file, process, &bytes[length..]))
}

/// Tells the distribution's own of the process, unless nobody has to ask for it.
fn asks(process: i32, systemd: i32) -> Option<UnixStream> {
    let file = std::fs::read_link(format!("/proc/{process}/exe")).ok()?;
    let name = file.file_name()?.to_str()?;
    if OWN.contains(&name) {
        return None;
    }
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).ok()?;
    let own = number_in(&status)?;
    let mut agent = UnixStream::connect(format!("/proc/{systemd}/root{SOCKET}")).ok()?;
    agent.write_all(&own.to_ne_bytes()).ok()?;
    agent.set_nonblocking(true).ok()?;
    Some(agent)
}

/// The process's number in its distribution: the one after the guest's. A container in there gives it more.
fn number_in(status: &str) -> Option<u32> {
    let numbers = status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))?;
    numbers.split_ascii_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr29_each_program_that_the_kernel_holds_is_let_on_by_its_own_file() {
        let one = |file: i32, process: i32| {
            let mut bytes = vec![0u8; 24];
            bytes[0] = 24;
            bytes[16..20].copy_from_slice(&file.to_ne_bytes());
            bytes[20..].copy_from_slice(&process.to_ne_bytes());
            bytes
        };
        let both = [one(5, 70), one(6, 71)].concat();
        let (file, process, rest) = event(&both).unwrap();
        assert_eq!((file, process), (5, 70));
        let (file, process, rest) = event(rest).unwrap();
        assert_eq!((file, process, rest.len()), (6, 71, 0));
        assert!(event(&both[..10]).is_none());
        // One that the kernel lost keeps none of those after it waiting.
        let lost = [one(-1, 0), one(7, 72)].concat();
        let (_, _, rest) = event(&lost).unwrap();
        assert_eq!(event(rest).map(|(file, ..)| file), Some(7));
        assert_eq!(number_in("Name:\ta\nNSpid:\t812\t45\n"), Some(45));
        assert_eq!(number_in("NSpid:\t812\t45\t2\n"), Some(45));
    }
}
