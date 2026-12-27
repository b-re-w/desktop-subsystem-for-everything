//! Files of the host's that are written anew when a setting changes, followed by the events of their folders (inotify).
//! Such a file is often a link, or is put in the place of the one before.

use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Watches the folder of each of `files`; how many it could. A folder watched before is once.
fn watch(inotify: &OwnedFd, files: &[PathBuf]) -> usize {
    let events = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE | libc::IN_DELETE;
    (files.iter().filter_map(|file| file.parent()))
        .filter(|folder| {
            let Ok(folder) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
                return false;
            };
            // SAFETY: a path that ends with a zero.
            unsafe { libc::inotify_add_watch(inotify.as_raw_fd(), folder.as_ptr(), events) >= 0 }
        })
        .count()
}

/// Files that are followed until this is dropped, on a thread that waits for nothing else.
pub(crate) struct FileWatch {
    stop: OwnedFd,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn descriptor(made: libc::c_int) -> Result<OwnedFd> {
    if made < 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: made just now, and the caller's own.
    Ok(unsafe { OwnedFd::from_raw_fd(made) })
}

impl FileWatch {
    /// Calls `changed` when one of `files` is another than before. Where they are is asked for again then. The thread
    /// is called `name`.
    pub(crate) fn new(
        name: &str,
        files: impl Fn() -> Vec<PathBuf> + Send + 'static,
        changed: Box<dyn Fn() + Send + Sync>,
    ) -> Result<Self> {
        // SAFETY: plain flags; the result is checked.
        let inotify = descriptor(unsafe { libc::inotify_init1(libc::IN_CLOEXEC) })?;
        // SAFETY: as above.
        let stop = descriptor(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC) })?;
        let mut known = files();
        if watch(&inotify, &known) == 0 {
            return Err(Error::other("none of their folders can be watched"));
        }
        let stopping = stop.as_raw_fd();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .stack_size(128 << 10)
            .spawn(move || {
                // In eights, for the events' alignment.
                let mut buffer = [0u64; 512];
                loop {
                    let wait = |fd| libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    let mut waits = [wait(inotify.as_raw_fd()), wait(stopping)];
                    // SAFETY: two entries of this frame's own; it waits until one is ready.
                    if unsafe { libc::poll(waits.as_mut_ptr(), 2, -1) } < 0 {
                        if Error::last_os_error().kind() == ErrorKind::Interrupted {
                            continue;
                        }
                        return;
                    }
                    if waits[1].revents != 0 {
                        return;
                    }
                    // SAFETY: the buffer is this frame's own and as long as is said.
                    let read = unsafe {
                        libc::read(
                            inotify.as_raw_fd(),
                            buffer.as_mut_ptr().cast(),
                            std::mem::size_of_val(&buffer),
                        )
                    };
                    if read <= 0 {
                        return;
                    }
                    // SAFETY: the bytes the call wrote, as bytes.
                    let events = unsafe {
                        std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), read as usize)
                    };
                    if names(events).any(|name| is_one_of(name, &known)) {
                        // The link may lead elsewhere now, and a folder may be new.
                        known = files();
                        watch(&inotify, &known);
                        changed();
                    }
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

fn is_one_of(name: &[u8], files: &[PathBuf]) -> bool {
    let named = |file: &Path| file.file_name().is_some_and(|it| it.as_bytes() == name);
    files.iter().any(|file| named(file))
}

/// The name of each event in a buffer of inotify's.
fn names(buffer: &[u8]) -> impl Iterator<Item = &[u8]> + '_ {
    const HEADER: usize = std::mem::size_of::<libc::inotify_event>();
    let mut at = 0;
    std::iter::from_fn(move || {
        let header = buffer.get(at..at + HEADER)?;
        // wd, mask, cookie, then the name's length, each four bytes.
        let length = u32::from_ne_bytes(header[12..16].try_into().ok()?) as usize;
        let name = buffer.get(at + HEADER..at + HEADER + length)?;
        at += HEADER + length;
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        Some(&name[..end])
    })
}

impl Drop for FileWatch {
    fn drop(&mut self) {
        let one = 1u64;
        // SAFETY: the descriptor is this one's, and eight bytes are what it takes.
        unsafe { libc::write(self.stop.as_raw_fd(), (&one as *const u64).cast(), 8) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
