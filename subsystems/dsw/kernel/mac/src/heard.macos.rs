//! A process that its parent traces has the parent told of each signal through the task's exception
//! port, before the signal does anything (`PT_SIGEXC`). The thread that took the signal waits for the
//! answer, and the others run on.
//!
//! The parent has to wait for the end of such a child twice. The host keeps who the parent was before
//! the child was traced, also when that is the one that traces it. The first wait only gives the child
//! back to that parent, as one that ended and that nobody has waited for yet. Without the second wait
//! every app that ends leaves its process behind, until the user may start no more of them.
//!
//! The App Sandbox lets no program be traced. That is an answer to what is asked here, so it is said
//! as one.
//!
//! The child here has a thread that works as a kernel's code would: it takes a lock in memory that both
//! processes share, changes the data there in steps, and lets go. The parent ends the child at random
//! moments, has that thread come to a place where it holds nothing, and answers only then.

use std::io::Error;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

const RECEIVE_RIGHT: u32 = 1;
const MAKE_SEND: u32 = 20;
const MASK_SOFTWARE: u32 = 1 << 5;
/// `EXCEPTION_DEFAULT` with codes of 64 bits.
const BEHAVIOR: i32 = 0x8000_0001u32 as i32;
const NO_STATE: i32 = 5;
const SEND: i32 = 1;
const RECEIVE: i32 = 2;
const WITH_TIMEOUT: i32 = 0x100;
const TIMED_OUT: i32 = 0x1000_4003;
/// The first code of a signal's exception. The second one is the signal.
const SOFT_SIGNAL: i64 = 0x10003;
/// The request that has a traced process's signals come as exceptions (`sys/ptrace.h`).
const PT_SIGEXC: libc::c_int = 12;
/// The request that says what the thread of an exception is to have for its signal, and that the process
/// runs again. Without it the host takes the process for one that stands still, and wakes no thread of it
/// for the signals that come later.
const PT_THUPDATE: libc::c_int = 13;

extern "C" {
    static mach_task_self_: u32;
    fn mach_port_allocate(task: u32, right: u32, name: *mut u32) -> i32;
    fn mach_port_insert_right(task: u32, name: u32, right: u32, kind: u32) -> i32;
    fn mach_port_deallocate(task: u32, name: u32) -> i32;
    fn task_set_exception_ports(task: u32, mask: u32, port: u32, how: i32, state: i32) -> i32;
    fn mach_msg(
        message: *mut u8,
        option: i32,
        send: u32,
        receive: u32,
        port: u32,
        timeout: u32,
        notify: u32,
    ) -> i32;
}

const CELLS: usize = 64;

/// What both processes see.
#[repr(C)]
struct Shared {
    lock: AtomicU32,
    finished: AtomicU64,
    cells: [AtomicU64; CELLS],
    /// The parent wants the thread to hold nothing, and the thread says that it does.
    come: AtomicU32,
    came: AtomicU32,
    /// Why the child could not be traced: the number of an error, and which request it was.
    refused: [AtomicI32; 2],
    ready: AtomicU32,
}

impl Shared {
    fn new() -> &'static Self {
        // SAFETY: new memory of zeros, which every field may be, for this process and its children.
        unsafe {
            let at = libc::mmap(
                std::ptr::null_mut(),
                size_of::<Self>(),
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_ANON,
                -1,
                0,
            );
            assert_ne!(at, libc::MAP_FAILED);
            &*at.cast()
        }
    }

    fn work(&self) -> ! {
        loop {
            while self.come.load(SeqCst) != 0 {
                self.came.store(1, SeqCst);
                std::thread::yield_now();
            }
            self.came.store(0, SeqCst);
            self.lock.store(1, SeqCst);
            for cell in &self.cells {
                cell.fetch_add(1, SeqCst);
                for _ in 0..50 {
                    std::hint::spin_loop();
                }
            }
            self.finished.fetch_add(1, SeqCst);
            self.lock.store(0, SeqCst);
        }
    }
}

/// The child: its first thread takes the signals and nothing else, as no thread that runs a
/// compartment may.
fn child(shared: &'static Shared) -> ! {
    for (index, request) in [libc::PT_TRACE_ME, PT_SIGEXC].into_iter().enumerate() {
        // SAFETY: both requests are about this process and take nothing.
        if unsafe { libc::ptrace(request, 0, std::ptr::null_mut(), 0) } != 0 {
            let error = Error::last_os_error().raw_os_error().unwrap_or(0);
            shared.refused[0].store(error, SeqCst);
            shared.refused[1].store(index as i32 + 1, SeqCst);
            // SAFETY: a plain call.
            unsafe { libc::_exit(1) };
        }
    }
    std::thread::spawn(|| shared.work());
    shared.ready.store(1, SeqCst);
    loop {
        // SAFETY: a plain call.
        unsafe { libc::pause() };
    }
}

fn until(what: &str, is: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !is() {
        assert!(Instant::now() < end, "{what} did not come");
        std::thread::yield_now();
    }
}

/// A port that the host tells of signals, and what it was told last.
struct Port {
    name: u32,
    message: [u32; 256],
}

impl Port {
    /// The next signal, which its process waits to be answered for.
    fn signal(&mut self) -> Option<i64> {
        // SAFETY: room for the message, whose length is given.
        let answer = unsafe {
            mach_msg(
                self.message.as_mut_ptr().cast(),
                RECEIVE | WITH_TIMEOUT,
                0,
                size_of_val(&self.message) as u32,
                self.name,
                2000,
                0,
            )
        };
        if answer == TIMED_OUT {
            return None;
        }
        assert_eq!(answer, 0, "{answer:#x}");
        // Behind the header of 24 bytes: how many ports, two of them of 12 bytes each, a word pair that
        // says how numbers are written, the exception, how many codes, and the codes.
        let code = |at: usize| {
            i64::from(self.message[at]) | (i64::from(self.message[at + 1] as i32) << 32)
        };
        assert_eq!((self.message[16], code(17)), (2, SOFT_SIGNAL));
        // SAFETY: the right to the task that came with the message. The thread's goes with the answer.
        unsafe { mach_port_deallocate(mach_task_self_, self.message[10]) };
        Some(code(19))
    }

    /// Lets the process `pid` go on, with `signal` in place of the one that was told, or with none.
    fn answer(&self, pid: libc::pid_t, signal: libc::c_int) {
        let thread = self.message[7];
        // SAFETY: a child that this process traces, and the right to its thread from the message.
        let updated = unsafe {
            let updated = libc::ptrace(PT_THUPDATE, pid, thread as usize as *mut _, signal);
            mach_port_deallocate(mach_task_self_, thread);
            updated
        };
        assert_eq!(updated, 0, "{}", Error::last_os_error());
        let mut reply = [0u32; 9];
        reply[0] = self.message[0] & 0x1F;
        reply[1] = size_of_val(&reply) as u32;
        reply[2] = self.message[2];
        reply[5] = self.message[5] + 100;
        (reply[6], reply[7]) = (self.message[13], self.message[14]);
        let len = reply[1];
        // SAFETY: a whole message.
        let answer = unsafe { mach_msg(reply.as_mut_ptr().cast(), SEND, len, 0, 0, 0, 0) };
        assert_eq!(answer, 0, "{answer:#x}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    /// Another program of the user's, as "Force Quit" does.
    User,
    /// The user again, while the parent has not answered for the first time.
    Twice,
    Root,
}

fn ends(pid: libc::pid_t, by: By) {
    if by == By::Root {
        let status = std::process::Command::new("sudo")
            .args(["-n", "/bin/kill", "-9", &pid.to_string()])
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }
    // SAFETY: a child of this process that it has not waited for.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
}

/// Waits for the end of the child, past what the host says of a traced one that stands still, and has
/// the host forget it.
fn ended(pid: libc::pid_t) -> i32 {
    let wait = || {
        let mut status = 0;
        // SAFETY: room for one number.
        let answer = unsafe { libc::waitpid(pid, &mut status, 0) };
        (answer, status)
    };
    let status = loop {
        let (answer, status) = wait();
        assert_eq!(answer, pid, "{}", Error::last_os_error());
        if !libc::WIFSTOPPED(status) {
            break status;
        }
    };
    // This process traced the child and is its parent too.
    assert_eq!(wait(), (pid, status), "{}", Error::last_os_error());
    let (answer, _) = wait();
    let error = Error::last_os_error();
    assert_eq!(
        (answer, error.raw_os_error()),
        (-1, Some(libc::ECHILD)),
        "the host still has the process {pid}"
    );
    status
}

/// The host does not let the child be traced.
pub struct Refused {
    request: &'static str,
    error: Error,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(to, "the host refuses {}: {}", self.request, self.error)
    }
}

pub fn main(rounds: u32, with_root: bool) -> Result<(), Refused> {
    let mut port = Port {
        name: 0,
        message: [0; 256],
    };
    // SAFETY: a port of this process's own. A child has the exception ports of its parent.
    unsafe {
        let task = mach_task_self_;
        assert_eq!(mach_port_allocate(task, RECEIVE_RIGHT, &mut port.name), 0);
        let made = mach_port_insert_right(task, port.name, port.name, MAKE_SEND);
        assert_eq!(made, 0);
        let set = task_set_exception_ports(task, MASK_SOFTWARE, port.name, BEHAVIOR, NO_STATE);
        assert_eq!(set, 0, "the host refuses the exception port: {set:#x}");
    }
    let mut random = 20_261_227u64;
    for (by, rounds) in [
        (By::User, rounds),
        (By::Twice, rounds.div_ceil(10)),
        (By::Root, rounds.div_ceil(100)),
    ] {
        if by == By::Root && !with_root {
            continue;
        }
        let (mut with_lock, mut took) = (0, Vec::new());
        for round in 0..rounds {
            let shared = Shared::new();
            // SAFETY: this process has one thread.
            let pid = match unsafe { libc::fork() } {
                0 => child(shared),
                pid => pid,
            };
            assert!(pid > 0, "{}", Error::last_os_error());
            until("the child", || {
                shared.ready.load(SeqCst) == 1 || shared.refused[1].load(SeqCst) != 0
            });
            let [error, request] = [0, 1].map(|at| shared.refused[at].load(SeqCst));
            if request != 0 {
                // SAFETY: a child of this process that ends by itself.
                unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
                return Err(Refused {
                    request: ["PT_TRACE_ME", "PT_SIGEXC"][request as usize - 1],
                    error: Error::from_raw_os_error(error),
                });
            }
            until("the first work", || shared.finished.load(SeqCst) > 0);

            if round == 0 && by == By::User {
                // A stop is heard too, and does nothing by itself once it is answered.
                // SAFETY: as in `ends`.
                assert_eq!(unsafe { libc::kill(pid, libc::SIGSTOP) }, 0);
                assert_eq!(port.signal(), Some(i64::from(libc::SIGSTOP)));
                let before = shared.finished.load(SeqCst);
                until("work while a stop waits for its answer", || {
                    shared.finished.load(SeqCst) > before
                });
                port.answer(pid, 0);
                let before = shared.finished.load(SeqCst);
                until("work after a stop", || {
                    shared.finished.load(SeqCst) > before
                });
                println!("SIGSTOP is told to the parent first, and the other thread runs on");
            }

            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let moment = Instant::now() + Duration::from_nanos(random % 300_000);
            while Instant::now() < moment {
                std::hint::spin_loop();
            }

            let begun = Instant::now();
            ends(pid, by);
            let told = port.signal();
            assert_eq!(
                told,
                Some(i64::from(libc::SIGKILL)),
                "SIGKILL was not told before the end"
            );
            with_lock += u32::from(shared.lock.load(SeqCst) == 1);
            if by == By::Twice {
                ends(pid, by);
            }
            shared.came.store(0, SeqCst);
            shared.come.store(1, SeqCst);
            until("the end of the work", || shared.came.load(SeqCst) == 1);
            took.push(begun.elapsed());
            assert_eq!(shared.lock.load(SeqCst), 0);
            let finished = shared.finished.load(SeqCst);
            assert!(shared
                .cells
                .iter()
                .all(|cell| cell.load(SeqCst) == finished));
            port.answer(pid, libc::SIGKILL);
            let status = ended(pid);
            assert!(
                libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL,
                "{status:#x}"
            );
            // SAFETY: memory that only the child that ended used too.
            unsafe { libc::munmap((&raw const *shared).cast_mut().cast(), size_of::<Shared>()) };
        }
        took.sort();
        println!(
            "SIGKILL {}, {rounds} times: always told first, {with_lock} times with the lock held, and \
             the work was finished in {:?} in the middle and {:?} at most",
            match by {
                By::User => "of the user's",
                By::Twice => "of the user's, twice",
                By::Root => "of root's",
            },
            took[took.len() / 2],
            took[took.len() - 1]
        );
    }
    Ok(())
}
