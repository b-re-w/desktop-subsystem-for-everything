//! Has DSL's service on the host run a program of Windows, and stands for it in the guest: the
//! program's output is written here, what is typed or read here goes to it, signals become what
//! Windows has for them, and its exit code is this program's.
//!
//! The kernel gives the program's file first, then the name it was called by and its arguments.

use std::ffi::{CString, OsString};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dsl_run_protocol::types::{
    ConsoleInput, ConsoleSize, Input, InputEnd, Interrupt, RunProgram, Stream,
};
use dsl_run_protocol::{decode, encode, Body, NOT_RUN, PIECE, SOCKET};
use dsx_transport::{host_link, Connection, FrameSender};

use crate::{arguments, handed, name, place, register, text, variables, PROGRAM, REGISTER};

/// What a shell adds to a signal's number for the exit code of what it ended.
const BY_SIGNAL: i32 = 128;

/// Takes back what a console asks of its terminal while it is there: keys told in Windows' own way,
/// word of the focus, and a hidden cursor.
const TERMINAL_AS_IT_WAS: &[u8] = b"\x1b[?9001l\x1b[?1004l\x1b[?25h";

/// The terminal's settings from before, while they are changed.
static BEFORE: Mutex<Option<libc::termios>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    if words.first().is_some_and(|word| word == REGISTER) {
        return match register_again() {
            Ok(()) => ExitCode::SUCCESS,
            Err(why) => {
                eprintln!("dsl-run: programs of Windows are not known to the kernel: {why}");
                ExitCode::FAILURE
            }
        };
    }
    let [program, typed, words @ ..] = words.as_slice() else {
        eprintln!("dsl-run is what the kernel starts in place of a program of Windows");
        return ExitCode::from(NOT_RUN as u8);
    };
    let code = run(program, typed, words).unwrap_or_else(|why| {
        put_back();
        eprintln!("dsl: {}: {why}", typed.to_string_lossy());
        NOT_RUN
    });
    leave(code)
}

/// Tells the kernel of this program again, from a distribution. The kernel keeps the file open for as
/// long as it knows of it, and with it the mount that it was opened in. So that is a mount of its own,
/// which is at no place: the distribution unmounts the one it sees as it ends.
fn register_again() -> io::Result<()> {
    const CLONE: libc::c_uint = 1;
    let flags = CLONE | libc::O_CLOEXEC as libc::c_uint;
    let program = CString::new(PROGRAM)?;
    // SAFETY: a NUL-terminated path; the descriptor it gives is this function's alone.
    let apart = unsafe {
        let made = libc::syscall(libc::SYS_open_tree, libc::AT_FDCWD, program.as_ptr(), flags);
        if made < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(made as i32)
    };
    register(&format!("/proc/self/fd/{}", apart.as_raw_fd()))
}

/// The host, which several threads tell something.
#[derive(Clone)]
struct Host(Arc<Mutex<Box<dyn FrameSender>>>);

impl Host {
    /// Whether it still takes anything.
    fn tell(&self, body: Body) -> bool {
        lock(&self.0).send(&encode(body)).is_ok()
    }
}

fn run(program: &OsString, typed: &OsString, words: &[OsString]) -> Result<i32, String> {
    let terminal = Terminal::of_this();
    let asked = asked(program, typed, words, &terminal)?;
    // Before any other thread, which has them as this one does.
    let signals = Signals::block();
    let mut connection = connect()?;
    let sender = connection.try_clone_sender();
    let host = Host(Arc::new(Mutex::new(
        sender.ok_or("the connection to the host goes one way only")?,
    )));
    let uses_console = Arc::new(AtomicBool::new(false));
    {
        let (host, uses_console, terminal) = (host.clone(), uses_console.clone(), terminal);
        std::thread::spawn(move || hear(&signals, &host, &uses_console, terminal));
    }
    let gone = "DSL's service on the host is gone";
    if !host.tell(Body::RunProgram(asked)) {
        return Err(gone.into());
    }
    let (wants, wanted) = channel();
    let mut wanted = Some(wanted);
    loop {
        let frame = connection.recv(None).map_err(|_| gone)?;
        match decode(&frame)? {
            Body::Started(started) => {
                uses_console.store(started.uses_console, Ordering::Release);
                if started.uses_console && terminal.answers {
                    make_raw(terminal.output)?;
                    let host = host.clone();
                    std::thread::spawn(move || typed_to(&host));
                }
            }
            Body::WantInput(_) => {
                if let Some(wanted) = wanted.take() {
                    let host = host.clone();
                    std::thread::spawn(move || read_to(&host, &wanted));
                }
                let _ = wants.send(());
            }
            Body::Output(output) => {
                let written = match output.stream() {
                    Stream::Output => write(io::stdout().as_fd(), &output.data),
                    Stream::Error => say(&output.data),
                    Stream::Console => match terminal.shows {
                        // SAFETY: one of this process's three streams, which stay open.
                        Some(fd) => write(unsafe { BorrowedFd::borrow_raw(fd) }, &output.data),
                        None => Ok(()),
                    },
                    Stream::Unspecified => Ok(()),
                };
                // Nobody reads it any more. The host ends the program as this one leaves.
                if written.is_err() {
                    return Ok(BY_SIGNAL + libc::SIGPIPE);
                }
            }
            Body::Exited(exited) => return Ok(exited.code as i32),
            Body::Refused(refused) => {
                put_back();
                eprintln!("dsl: {}: {}", typed.to_string_lossy(), refused.why);
                return Ok(refused.code);
            }
            _ => return Err("the host said something this program does not know".into()),
        }
    }
}

/// What the host is asked for.
fn asked(
    program: &OsString,
    typed: &OsString,
    words: &[OsString],
    terminal: &Terminal,
) -> Result<RunProgram, String> {
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").map_err(|why| why.to_string())?;
    let program = std::fs::canonicalize(program).map_err(|why| why.to_string())?;
    let program = text(program.as_os_str(), "the program's path")?;
    // One that was deleted has no path.
    let folder = std::env::current_dir().unwrap_or_else(|_| Path::new("/").to_owned());
    let folder = text(folder.as_os_str(), "the current folder")?;
    Ok(RunProgram {
        name: name(typed, &program),
        arguments: arguments(words, &mounts)?,
        folder: place(&folder, &mounts),
        variables: variables(|name| std::env::var_os(name), &mounts)?,
        input_is_console: is_terminal(0),
        output_is_console: is_terminal(1),
        error_is_console: is_terminal(2),
        error_with_output: same(1, 2),
        answers: terminal.answers,
        size: Some(terminal.size()),
        program: place(&program, &mounts),
    })
}

/// The connection that the guest's first program opens for this distribution.
fn connect() -> Result<Box<dyn Connection>, String> {
    let none =
        |why: &dyn std::fmt::Display| format!("programs of Windows cannot be run from here: {why}");
    let asks = UnixStream::connect(SOCKET).map_err(|why| none(&why))?;
    let link = handed::take(&asks).map_err(|why| none(&why))?;
    let link = link.ok_or_else(|| none(&"DSL's service on the host does not answer"))?;
    Ok(host_link::framed(link))
}

fn is_terminal(fd: i32) -> bool {
    // SAFETY: a plain value.
    unsafe { libc::isatty(fd) == 1 }
}

/// Whether two descriptors are of the same file or pipe.
fn same(one: i32, other: i32) -> bool {
    let of = |fd: i32| {
        // SAFETY: plain data to fill, for which all zeros is a value.
        let mut about: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: a plain value, and data to fill.
        (unsafe { libc::fstat(fd, &mut about) } == 0).then_some((about.st_dev, about.st_ino))
    };
    of(one).is_some_and(|file| of(other) == Some(file))
}

/// The terminal that this program was started in.
#[derive(Clone, Copy)]
struct Terminal {
    /// The stream that the program's console is shown on, if one is a terminal.
    shows: Option<i32>,
    /// Whether what is typed is for this program: its input is the terminal, and it is not one that
    /// runs beside the shell.
    answers: bool,
    /// Whether its output is the terminal.
    output: bool,
}

impl Terminal {
    fn of_this() -> Terminal {
        // SAFETY: plain values.
        let foreground = unsafe { libc::tcgetpgrp(0) == libc::getpgrp() };
        Terminal {
            shows: [1, 2, 0].into_iter().find(|fd| is_terminal(*fd)),
            answers: is_terminal(0) && foreground,
            output: is_terminal(1),
        }
    }

    fn size(&self) -> ConsoleSize {
        // SAFETY: plain data to fill, for which all zeros is a value.
        let mut size: libc::winsize = unsafe { std::mem::zeroed() };
        if let Some(fd) = self.shows {
            // SAFETY: an open descriptor, and data to fill. One without a size leaves zeros.
            unsafe { libc::ioctl(fd, libc::TIOCGWINSZ as _, &mut size) };
        }
        ConsoleSize {
            rows: size.ws_row.into(),
            cols: size.ws_col.into(),
        }
    }
}

/// Has the terminal give each key as it is typed, Ctrl+C too, and show none: the program's console
/// does. `output_too` has it take the console's output as it is; without it, what others write to
/// the terminal at the same time, as the next program of a pipe does, keeps its lines.
fn make_raw(output_too: bool) -> Result<(), String> {
    let failed = || format!("the terminal: {}", io::Error::last_os_error());
    let mut before = lock(&BEFORE);
    // SAFETY: plain data to fill, for which all zeros is a value.
    let mut settings: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: a plain value, and data to fill.
    if unsafe { libc::tcgetattr(0, &mut settings) } != 0 {
        return Err(failed());
    }
    let mut raw = settings;
    // SAFETY: data that was filled.
    unsafe { libc::cfmakeraw(&mut raw) };
    if !output_too {
        raw.c_oflag = settings.c_oflag;
    }
    // SAFETY: a plain value, and data that was filled.
    if unsafe { libc::tcsetattr(0, libc::TCSADRAIN, &raw) } != 0 {
        return Err(failed());
    }
    *before = Some(settings);
    Ok(())
}

/// Gives the terminal back as it was.
fn put_back() {
    if let Some(before) = lock(&BEFORE).take() {
        // SAFETY: the terminal's descriptor, which was its input's too.
        let _ = write(unsafe { BorrowedFd::borrow_raw(0) }, TERMINAL_AS_IT_WAS);
        // SAFETY: a plain value, and the settings it had.
        unsafe { libc::tcsetattr(0, libc::TCSADRAIN, &before) };
    }
}

fn leave(code: i32) -> ! {
    put_back();
    std::process::exit(code);
}

/// Writes an error's text. A terminal whose output is taken as it is needs both characters of a
/// line's end.
fn say(data: &[u8]) -> io::Result<()> {
    let raw = is_terminal(2) && lock(&BEFORE).is_some();
    if !raw {
        return write(io::stderr().as_fd(), data);
    }
    let lines: Vec<&[u8]> = data.split(|byte| *byte == b'\n').collect();
    write(io::stderr().as_fd(), &lines.join(&b"\r\n"[..]))
}

/// Writes all of it, past the buffers of `std::io`.
fn write(to: BorrowedFd<'_>, data: &[u8]) -> io::Result<()> {
    std::fs::File::from(to.try_clone_to_owned()?).write_all(data)
}

/// What is read next from this program's input, and nothing at its end.
fn read(buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        // SAFETY: room of this length.
        let length = unsafe { libc::read(0, buffer.as_mut_ptr().cast(), buffer.len()) };
        if let Ok(length) = usize::try_from(length) {
            return Ok(length);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Sends what is typed.
fn typed_to(host: &Host) {
    let mut buffer = vec![0; PIECE];
    while let Ok(length @ 1..) = read(&mut buffer) {
        let data = buffer[..length].to_vec();
        if !host.tell(Body::ConsoleInput(ConsoleInput { data })) {
            return;
        }
    }
}

/// Reads this program's input as the program on the host takes it, one piece each time: what it
/// leaves is there for who reads next.
fn read_to(host: &Host, wanted: &Receiver<()>) {
    let mut buffer = vec![0; PIECE];
    while wanted.recv().is_ok() {
        let length = read(&mut buffer).unwrap_or(0);
        let data = buffer[..length].to_vec();
        let body = match length {
            0 => Body::InputEnd(InputEnd {}),
            _ => Body::Input(Input { data }),
        };
        if !host.tell(body) || length == 0 {
            return;
        }
    }
}

/// The signals that become something else for a program of Windows.
struct Signals(libc::sigset_t);

impl Signals {
    fn block() -> Signals {
        // SAFETY: a set of this call's own, made empty before it is used.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for signal in [
                libc::SIGINT,
                libc::SIGWINCH,
                libc::SIGTERM,
                libc::SIGHUP,
                libc::SIGQUIT,
            ] {
                libc::sigaddset(&mut set, signal);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            Signals(set)
        }
    }

    /// Sleeps until one comes.
    fn next(&self) -> i32 {
        let mut signal = 0;
        // SAFETY: a set that was filled, and a value to fill.
        while unsafe { libc::sigwait(&self.0, &mut signal) } != 0 {}
        signal
    }
}

fn hear(signals: &Signals, host: &Host, uses_console: &AtomicBool, terminal: Terminal) {
    loop {
        match signals.next() {
            libc::SIGWINCH => {
                host.tell(Body::ConsoleSize(terminal.size()));
            }
            // The program decides what Ctrl+C is to it. One without the terminal never hears it,
            // and goes on without this program.
            libc::SIGINT if uses_console.load(Ordering::Acquire) => {
                host.tell(Body::Interrupt(Interrupt {}));
            }
            signal => leave(BY_SIGNAL + signal),
        }
    }
}
