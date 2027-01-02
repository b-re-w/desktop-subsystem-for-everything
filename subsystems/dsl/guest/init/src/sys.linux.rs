//! The system calls the guest's first process makes, each with its error said.

use std::ffi::CString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The last system call's error, with what was being done.
pub fn fail(what: &str) -> io::Error {
    let error = io::Error::last_os_error();
    io::Error::new(error.kind(), format!("{what}: {error}"))
}

pub fn c(text: &str) -> CString {
    CString::new(text).expect("no NUL in a name DSL makes")
}

pub fn c_path(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).expect("no NUL in a path DSL makes")
}

/// `mount(2)`, making the folder it is mounted at first. An empty `kind` or `data` is none.
pub fn mount(
    source: &str,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    data: &str,
) -> io::Result<()> {
    // Nothing is made where something is: the folder may be in a file system nobody writes.
    if !target.exists() {
        std::fs::create_dir_all(target)?;
    }
    let (source_c, target_c, kind_c, data_c) = (c(source), c_path(target), c(kind), c(data));
    let given = |text: &CString| match text.as_bytes() {
        [] => std::ptr::null(),
        _ => text.as_ptr(),
    };
    // SAFETY: every pointer is null or a NUL-terminated string that outlives the call.
    let done = unsafe {
        libc::mount(
            source_c.as_ptr(),
            target_c.as_ptr(),
            given(&kind_c),
            flags,
            given(&data_c).cast(),
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(fail(&format!("mounting {source} at {}", target.display()))),
    }
}

/// Takes what is mounted at `target`, and all that is mounted in it, out of this namespace.
pub fn unmount(target: &Path) {
    let target = c_path(target);
    // SAFETY: a NUL-terminated path. Nothing being mounted there is as good.
    unsafe { libc::umount2(target.as_ptr(), libc::MNT_DETACH) };
}

/// Makes `root` this process's `/`, where the first files were.
pub fn enter(root: &Path) -> io::Result<()> {
    std::env::set_current_dir(root)?;
    mount(".", Path::new("/"), "", libc::MS_MOVE, "")?;
    chroot_here()
}

/// Makes the current folder this process's `/`.
pub fn chroot_here() -> io::Result<()> {
    // SAFETY: a NUL-terminated path.
    if unsafe { libc::chroot(c".".as_ptr()) } != 0 {
        return Err(fail("chroot"));
    }
    std::env::set_current_dir("/")
}

/// A child that is a copy of this process as [`fork`] makes it, in new namespaces of the kinds
/// `flags` names: 0 in the child and its number here.
///
/// The C library makes no such child itself, and one that it did not make has a memory allocator
/// that a thread of this process may have held. So this thread says that its next child is the first
/// process of a namespace of process numbers, which changes nothing for itself, and the C library
/// makes that one. The child enters the other namespaces by itself.
pub fn fork_in(flags: libc::c_int) -> io::Result<libc::pid_t> {
    let (mut told, mut tells) = std::os::unix::net::UnixStream::pair()?;
    let numbers = std::fs::File::open("/proc/thread-self/ns/pid")?;
    // SAFETY: changes only where this thread's next child is.
    if unsafe { libc::unshare(flags & libc::CLONE_NEWPID) } != 0 {
        return Err(fail("a namespace of process numbers"));
    }
    let made = fork();
    if matches!(made, Ok(0)) {
        drop(told);
        // SAFETY: changes this new process alone.
        if unsafe { libc::unshare(flags & !libc::CLONE_NEWPID) } != 0 {
            say(&format!("dsl-init: {}", fail("new namespaces")));
            end(1);
        }
        let _ = tells.write_all(&[1]);
        return Ok(0);
    }
    drop(tells);
    // SAFETY: an open descriptor of this process's own namespace.
    let back = match unsafe { libc::setns(numbers.as_raw_fd(), libc::CLONE_NEWPID) } {
        0 => Ok(()),
        _ => Err(fail("this program's own process numbers")),
    };
    let pid = made?;
    let entered = back.and_then(|()| {
        (told.read_exact(&mut [0]))
            .map_err(|_| io::Error::other("no process could be made in namespaces of its own"))
    });
    if let Err(why) = entered {
        // SAFETY: a signal to a child of this process that was not waited for yet.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        wait(pid)?;
        return Err(why);
    }
    Ok(pid)
}

/// Ends a child of [`fork`], with nothing of the parent's done a second time.
pub fn end(code: libc::c_int) -> ! {
    // SAFETY: it does not come back.
    unsafe { libc::_exit(code) }
}

/// A child that is a copy of this process, which may have other threads: 0 in the child and its
/// number here. The C library sees to its own locks, such as the memory allocator's. The child
/// does not take the ones of Rust's `std::io` for its output, which another thread may have held.
pub fn fork() -> io::Result<libc::pid_t> {
    // SAFETY: musl's `fork` leaves the child a memory allocator it can use, and the child uses
    // nothing else that a thread of the parent may have held.
    match unsafe { libc::fork() } {
        -1 => Err(fail("starting a process")),
        pid => Ok(pid),
    }
}

/// Says a line without the lock of `eprintln!`, for a child of [`fork`].
pub fn say(line: &str) {
    let line = format!("{line}\n");
    // SAFETY: bytes that outlive the call. A console that takes nothing loses the line.
    unsafe { libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), line.len()) };
}

/// Runs `arguments[0]` in place of this program. It comes back only with why it could not.
pub fn exec(arguments: &[String], environment: &[&str]) -> io::Error {
    let arguments: Vec<CString> = arguments.iter().map(|text| c(text)).collect();
    let environment: Vec<CString> = environment.iter().map(|text| c(text)).collect();
    let list = |texts: &[CString]| -> Vec<*const libc::c_char> {
        texts
            .iter()
            .map(|text| text.as_ptr())
            .chain([std::ptr::null()])
            .collect()
    };
    let (argv, envp) = (list(&arguments), list(&environment));
    // SAFETY: NUL-terminated lists of NUL-terminated strings, which outlive the call.
    unsafe { libc::execve(argv[0], argv.as_ptr(), envp.as_ptr()) };
    fail(&format!("running {}", arguments[0].to_string_lossy()))
}

/// Waits for the child `pid` to end.
pub fn wait(pid: libc::pid_t) -> io::Result<libc::c_int> {
    let mut status = 0;
    // SAFETY: a child of this process.
    while unsafe { libc::waitpid(pid, &mut status, 0) } < 0 {
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(fail("waiting for a process"));
        }
    }
    Ok(status)
}

/// A descriptor of the process `pid`, which stays that process's.
pub fn open_process(pid: libc::pid_t) -> io::Result<OwnedFd> {
    // SAFETY: plain values; the result is a new descriptor of this process's.
    let process = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as libc::c_int;
    if process < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor was made above and is this value's own.
    Ok(unsafe { OwnedFd::from_raw_fd(process) })
}

/// Closes every descriptor of a new process but its input and its outputs. What was opened before
/// it began is not used in it any more.
pub fn close_all() {
    // SAFETY: plain values. The values that hold those descriptors are never dropped here.
    unsafe { libc::syscall(libc::SYS_close_range, 3, libc::c_uint::MAX, 0) };
}

/// Waits for the process `pid`, whose child it may not be, to end. One that ended already is not
/// waited for.
pub fn wait_for_end(pid: libc::pid_t) -> io::Result<()> {
    let process = match open_process(pid) {
        Ok(process) => process,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut wait = libc::pollfd {
        fd: process.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: a list of one, which outlives the call.
    while unsafe { libc::poll(&mut wait, 1, -1) } < 0 {
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(fail("waiting for the end of a process"));
        }
    }
    Ok(())
}

/// A child that has ended, if one has and nobody asked yet.
pub fn ended_child() -> Option<(libc::pid_t, libc::c_int)> {
    let mut status = 0;
    // SAFETY: asks for any child, and does not wait.
    let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
    (pid > 0).then_some((pid, status))
}

/// Signals that are read as they come instead of interrupting.
pub struct Signals {
    fd: libc::c_int,
    before: libc::sigset_t,
}

impl Signals {
    pub fn block(signals: &[libc::c_int]) -> io::Result<Self> {
        // SAFETY: the sets are this call's own, and made empty before they are used.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            let mut before: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for signal in signals {
                libc::sigaddset(&mut set, *signal);
            }
            if libc::sigprocmask(libc::SIG_BLOCK, &set, &mut before) != 0 {
                return Err(fail("blocking signals"));
            }
            match libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) {
                -1 => Err(fail("signalfd")),
                fd => Ok(Signals { fd, before }),
            }
        }
    }

    pub fn fd(&self) -> libc::c_int {
        self.fd
    }

    /// The next signal that came, if one did.
    pub fn next(&self) -> io::Result<Option<libc::c_int>> {
        // SAFETY: plain data, for which all zeros is a value.
        let mut came: libc::signalfd_siginfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&came);
        // SAFETY: the buffer has this size.
        let read = unsafe { libc::read(self.fd, (&raw mut came).cast(), size) };
        if read == size as isize {
            return Ok(Some(came.ssi_signo as libc::c_int));
        }
        match io::Error::last_os_error().kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(None),
            _ => Err(fail("reading a signal")),
        }
    }

    /// Gives a child, before it runs another program, the signals as they were.
    pub fn restore(&self) {
        // SAFETY: the set this process began with.
        unsafe { libc::sigprocmask(libc::SIG_SETMASK, &self.before, std::ptr::null_mut()) };
    }
}
