//! An app's process, on both sides: what it does, and how the kernel's process starts it and hears
//! of it.

use dsw_small_kernel::guest::{Call, Guest};
use dsx_process::first_to_go::go_before_others;
use dsx_process::group::Weight;
use dsx_process::priority::Level;
use dsx_process::stand_in::{beside, hears, StandIn, Told, Went};
use dsx_syscall::compartment::End;
use std::io::{Error, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, IntoRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// The arguments that say what this program is to be when it is not the kernel's process.
const APP: &str = "--app";
const FIRST_TO_GO: &str = "--first-to-go";
const BUSY: &str = "--busy";

/// This program as something else than the kernel's process, when its arguments say so.
pub fn other_than_kernel() {
    let arguments: Vec<String> = std::env::args().collect();
    match arguments.get(1).map(String::as_str) {
        Some(APP) => app(
            arguments[2].parse().expect("the app's number"),
            arguments.get(3).map(Path::new),
        ),
        Some(FIRST_TO_GO) => {
            go_before_others().expect("to go before the apps");
            let mut output = std::io::stdout();
            output.write_all(&[1]).unwrap();
            output.flush().unwrap();
            loop {
                // SAFETY: a plain call.
                unsafe { libc::pause() };
            }
        }
        Some(BUSY) => loop {
            std::hint::spin_loop();
        },
        _ => {}
    }
}

/// A process that only waits, and that the host is to end before the apps.
pub fn goes_first() -> Child {
    let mut command = again(FIRST_TO_GO);
    command.stdout(Stdio::piped());
    let mut process = command.spawn().expect("a process that waits");
    let mut said = [0];
    let mut says = process.stdout.take().unwrap();
    says.read_exact(&mut said)
        .expect("the process that is to go first ended as it began");
    process
}

/// A process that uses all of a processor.
pub fn busy() -> Child {
    again(BUSY).spawn().expect("a busy process")
}

/// The processors that this program may use.
pub fn processors() -> Vec<usize> {
    // SAFETY: a set of this function's own, of which zero is a valid value, with its length.
    unsafe {
        let mut may: libc::cpu_set_t = std::mem::zeroed();
        let answer = libc::sched_getaffinity(0, size_of_val(&may), &mut may);
        assert_eq!(answer, 0, "{}", Error::last_os_error());
        (0..libc::CPU_SETSIZE as usize)
            .filter(|&processor| libc::CPU_ISSET(processor, &may))
            .collect()
    }
}

/// Has the first thread of `process` stay on `processor`.
pub fn stays_on(process: &Child, processor: usize) {
    // SAFETY: as above, and a child that was not waited for.
    unsafe {
        let mut only: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(processor, &mut only);
        let pid = process.id() as libc::pid_t;
        let answer = libc::sched_setaffinity(pid, size_of_val(&only), &only);
        assert_eq!(answer, 0, "{}", Error::last_os_error());
    }
}

fn again(as_what: &str) -> Command {
    let mut command = Command::new("/proc/self/exe");
    command.arg(as_what);
    // SAFETY: one call that only changes the new process.
    unsafe {
        command.pre_exec(
            || match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) {
                0 => Ok(()),
                _ => Err(Error::last_os_error()),
            },
        );
    }
    command
}

const GROW: libc::c_int = libc::SIGUSR2;

/// The app `number`, whose guest is what this process reads from. `group` is its control group, where
/// the kernel's process brings it forward to interrupt it.
fn app(number: u64, group: Option<&Path>) -> ! {
    hears().expect("a signal's handler");
    // SAFETY: a set of this function's own, and this process's only thread.
    let grows = unsafe {
        let mut grows: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut grows);
        libc::sigaddset(&mut grows, GROW);
        libc::pthread_sigmask(libc::SIG_BLOCK, &grows, std::ptr::null_mut());
        grows
    };
    std::thread::spawn(move || grow(grows));

    let input = std::io::stdin();
    let memory = input.as_fd().try_clone_to_owned().expect("the guest");
    // SAFETY: a descriptor of the guest's memory that was just made for this. Both live for as long as
    // the process.
    let guest = Box::leak(Box::new(
        unsafe { Guest::open(memory.into_raw_fd() as usize) }.expect("the guest's memory"),
    ));
    // SAFETY: the guest is never freed.
    let compartment = unsafe { guest.compartment(number) }.expect("a compartment");
    let own = guest.own(number).expect("the app's own code");
    let weight = group.map(|group| Weight::of(group).expect("the group's weight"));
    // SAFETY: the compartment lives until the process ends, since this function never returns.
    let told = unsafe { beside(&compartment, own) }.expect("the process beside");
    let mut output = std::io::stdout();
    for word in told {
        output.write_all(&word.to_le_bytes()).unwrap();
    }
    output.flush().unwrap();

    let processor = compartment.processor();
    loop {
        match processor.run() {
            // The process beside had the code away.
            End::Missing => {}
            End::Signal => {
                if let Some(weight) = &weight {
                    // Forward until nothing of the kernel's is left to do here, and then behind again.
                    processor.finish(own);
                    weight.give(Level::Lowest).expect("the group's weight");
                }
            }
            end => {
                let known = guest.explain(&processor.state(), processor.exit_reason());
                panic!("the app {number} ended a run with {end:?}\n{known}")
            }
        }
    }
}

/// Takes memory until the host has none left, from the signal on that tells it to.
fn grow(on: libc::sigset_t) {
    let mut signal = 0;
    // SAFETY: a set of signals and room for one of them.
    unsafe { libc::sigwait(&on, &mut signal) };
    let mut taken = Vec::new();
    loop {
        taken.push(vec![1u8; 4 << 20]);
        std::hint::black_box(&taken);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // One that ended already is only waited for once.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// An app as the kernel's process has it.
pub struct App {
    pub number: u64,
    pub process: Child,
    pub beside: StandIn,
}

impl App {
    /// Makes the app `number` anew, which calls the kernel for updates without end, and starts it.
    pub fn start(guest: &Guest, number: u64, group: Option<&Path>) -> Self {
        guest.make(number, Call::Update, 0);
        // SAFETY: the guest keeps the descriptor for longer than this statement.
        let memory = unsafe { BorrowedFd::borrow_raw(guest.handle() as RawFd) };
        let mut command = again(APP);
        command.arg(number.to_string());
        command.args(group);
        command.stdin(Stdio::from(memory.try_clone_to_owned().unwrap()));
        command.stdout(Stdio::piped());
        let mut process = command.spawn().expect("the app's process");
        let mut told: Told = [0; 3];
        let mut says = process.stdout.take().unwrap();
        for word in &mut told {
            let mut bytes = [0; 8];
            says.read_exact(&mut bytes)
                .expect("the app's process ended as it began");
            *word = u64::from_le_bytes(bytes);
        }
        let beside = StandIn::of(&process, told).expect("the process beside");
        Self {
            number,
            process,
            beside,
        }
    }

    pub fn signal(&self, signal: libc::c_int) {
        // SAFETY: a child of this process that it has not waited for.
        let answer = unsafe { libc::kill(self.process.id() as libc::pid_t, signal) };
        assert_eq!(answer, 0, "{}", Error::last_os_error());
    }

    pub fn grow(&self) {
        self.signal(GROW);
    }

    /// What the host counts for the app when it has no memory left.
    pub fn score(&self) -> String {
        let file = format!("/proc/{}/oom_score", self.process.id());
        std::fs::read_to_string(file).unwrap_or_else(|error| error.to_string())
    }

    /// Waits until the app's process stands still.
    pub fn wait_stopped(&self) {
        let mut status = 0;
        // SAFETY: room for one number.
        let answer = unsafe {
            libc::waitpid(
                self.process.id() as libc::pid_t,
                &mut status,
                libc::WUNTRACED,
            )
        };
        assert!(answer > 0, "{}", Error::last_os_error());
        assert!(libc::WIFSTOPPED(status), "{status:#x}");
    }

    /// Ends the app's process as the host does, wherever it is, and waits until it has ended.
    pub fn kill(&mut self) -> ExitStatus {
        self.process.kill().unwrap();
        let status = self.process.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
        status
    }

    pub fn in_kernel(&self) -> bool {
        self.beside.processor().state().in_kernel()
    }

    /// Waits for the process beside, which was told to go on.
    pub fn finished(&self, guest: &Guest) {
        let went = self.beside.wait().unwrap();
        if went != Went::Finished {
            let processor = self.beside.processor();
            let known = guest.explain(&processor.state(), processor.exit_reason());
            panic!("the work of the app {} went {went:?}\n{known}", self.number);
        }
    }

    /// Waits until the kernel has finished an update for the app after `before` of them.
    pub fn wait_past(&mut self, guest: &Guest, before: u64) {
        let until = Instant::now() + Duration::from_secs(10);
        while guest.done(self.number) <= before {
            if let Some(status) = self.process.try_wait().unwrap() {
                panic!("the app {} has ended: {status}", self.number);
            }
            assert!(Instant::now() < until, "the app {} is stuck", self.number);
            std::thread::yield_now();
        }
    }

    /// As [`App::wait_past`], from now on.
    pub fn wait_on(&mut self, guest: &Guest) {
        self.wait_past(guest, guest.done(self.number));
    }
}
