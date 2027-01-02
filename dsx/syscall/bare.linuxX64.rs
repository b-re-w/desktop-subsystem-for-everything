//! The kernel's own compartment on a Linux host: a machine of KVM's. Each of its processors runs in a thread of its own.
//!
//! KVM keeps each processor's own interrupt controller and its timer, so a processor that waits
//! sleeps in the host until there is something for it. It also carries what one processor says to another by these: the
//! first has the others begin so.

use crate::bare::{
    described, Controller, Counts, Left, SeenTo, Standing, Start, Table, HYPERVISORS,
};
use crate::compartment::{
    asked, kvm, owned, supported, take_room, Msr, Page, Slot, State, Table as Held, CREATE_VCPU,
    CREATE_VM, EXIT_HLT, EXIT_IO, EXIT_SHUTDOWN, GET_SREGS, GET_TSC_KHZ, GET_VCPU_MMAP_SIZE,
    SET_CPUID2, SET_USER_MEMORY_REGION,
};
use crate::compartment::{set_msrs, Segment};
use crate::x86_64::{Reg, Value};
use dsx_memory::Pool;
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Result};
use std::marker::PhantomData;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

const ENABLE_CAP: u64 = 0x4068_AEA3;
const CHECK_EXTENSION: u64 = crate::compartment::CHECK_EXTENSION;
const CAP_SPLIT_IRQCHIP: u32 = 121;
const CAP_USER_SPACE_MSR: u32 = 188;
const CAP_MAX_VCPUS: u64 = 66;
const SIGNAL_MSI: u64 = 0x4020_AEA5;
const SET_SIGNAL_MASK: u64 = 0x4004_AE8B;
const GET_LAPIC: u64 = 0x8400_AE8E;
/// Registers that KVM does not know, and values it does not take.
const MSR_UNKNOWN_OR_INVALID: u64 = 3;

const EXIT_MMIO: u32 = 6;
const EXIT_FAIL_ENTRY: u32 = 9;
const EXIT_INTERNAL_ERROR: u32 = 17;
const EXIT_RDMSR: u32 = 29;
const EXIT_WRMSR: u32 = 30;

/// Where the shared page says what an exit was for.
const REASON: usize = 32;

#[repr(C)]
struct Capability {
    number: u32,
    flags: u32,
    with: [u64; 4],
    pad: [u8; 64],
}
const _: () = assert!(size_of::<Capability>() == 104);

/// An interrupt as a device tells of it: by a write of `data` to an address of the processors' controllers.
#[repr(C)]
struct Message {
    address: u64,
    data: u32,
    flags: u32,
    device: u32,
    pad: [u8; 12],
}
const _: () = assert!(size_of::<Message>() == 32);

/// The read that is to be answered.
enum Asked {
    Nothing,
    /// Where in the shared page the answer goes, and how long it is.
    Port(usize, usize),
    Register,
}

/// What KVM says of a processor of its own.
pub fn ticks() -> Result<u64> {
    let kvm = kvm()?;
    // SAFETY: each request takes a number.
    let thousands = unsafe {
        let vm = owned(asked(kvm.as_raw_fd(), CREATE_VM, 0)?);
        let vcpu = owned(asked(vm.as_raw_fd(), CREATE_VCPU, 0)?);
        asked(vcpu.as_raw_fd(), GET_TSC_KHZ, 0)?
    };
    Ok(thousands as u64 * 1000)
}

/// What ends a run for another thread. KVM has no other way than a signal to the thread that runs the processor.
///
/// That thread keeps it off, and KVM lets it in for as long as a run goes on and no longer. So it ends the run and never
/// gets further: nobody's handler is called, and what the process does with the signal stays as it is. One that comes
/// between two runs waits for the next. It is the one that a program without a handler takes no notice of, so one
/// that is left over when the compartment goes does nothing either.
const STOPS: libc::c_int = libc::SIGURG;

/// Who runs a processor.
enum Runner {
    /// Nobody yet, and whether it is to stop before it begins.
    None {
        is_stopped: bool,
    },
    Thread(libc::pid_t),
    /// It is gone.
    Over,
}

/// The threads that run the processors, for as long as there are any.
#[derive(Clone)]
pub struct Stopper(Arc<[Mutex<Runner>]>);

impl Stopper {
    fn of(count: u32) -> Self {
        let one = |_| Mutex::new(Runner::None { is_stopped: false });
        Self((0..count).map(one).collect())
    }

    pub fn ran(&self) -> Option<Duration> {
        let threads = (0..self.0.len() as u32).filter_map(|index| match *self.of_one(index) {
            Runner::Thread(thread) => Some(thread),
            _ => None,
        });
        // The first number is how long the thread was on a processor, the guest's code among it, in billionths of a second.
        let ran = threads.filter_map(|thread| {
            let told =
                std::fs::read_to_string(format!("/proc/self/task/{thread}/schedstat")).ok()?;
            told.split_whitespace().next()?.parse().ok()
        });
        ran.reduce(|one: u64, other| one + other)
            .map(Duration::from_nanos)
    }

    pub fn seen_to(&self) -> Vec<SeenTo> {
        Vec::new()
    }

    fn of_one(&self, index: u32) -> MutexGuard<'_, Runner> {
        let one = &self.0[index as usize];
        one.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn stop(&self) -> Result<()> {
        for index in 0..self.0.len() as u32 {
            // Held until the call is over, so that the thread is not another one meanwhile.
            let thread = match &mut *self.of_one(index) {
                Runner::Over => continue,
                Runner::None { is_stopped } => {
                    *is_stopped = true;
                    continue;
                }
                Runner::Thread(thread) => *thread,
            };
            // SAFETY: the call takes numbers alone.
            let done = unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), thread, STOPS) };
            let why = Error::last_os_error();
            // A thread that ended runs nothing.
            if done != 0 && why.raw_os_error() != Some(libc::ESRCH) {
                return Err(why);
            }
        }
        Ok(())
    }
}

/// Keeps the signal of a [`Stopper`] off the thread that made this, until it goes.
struct Stops {
    /// The thread, as it knows itself.
    thread: std::thread::ThreadId,
    /// What the thread kept off before.
    before: libc::sigset_t,
}

/// A set of signals with nothing in it, and one with that signal alone.
fn signals() -> [libc::sigset_t; 2] {
    // SAFETY: each is a plain value that the calls fill.
    unsafe {
        let mut sets: [libc::sigset_t; 2] = std::mem::zeroed();
        libc::sigemptyset(&mut sets[0]);
        libc::sigemptyset(&mut sets[1]);
        libc::sigaddset(&mut sets[1], STOPS);
        sets
    }
}

impl Stops {
    /// For the thread that this is called in.
    fn begin() -> Result<Self> {
        let [mut before, own] = signals();
        // SAFETY: a set to read and one to fill.
        match unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &own, &mut before) } {
            0 => {}
            why => return Err(Error::from_raw_os_error(why)),
        }
        Ok(Self {
            thread: std::thread::current().id(),
            before,
        })
    }

    fn is_this_thread(&self) -> bool {
        self.thread == std::thread::current().id()
    }

    /// What the thread is to keep off while the processor runs, as KVM takes it: how many bytes it has, and a bit for each
    /// signal from the first on.
    fn while_it_runs(&self) -> [u32; 3] {
        const SIGNALS: libc::c_int = 64;
        let mut kept = 0u64;
        for signal in (1..=SIGNALS).filter(|signal| *signal != STOPS) {
            // SAFETY: a set that the call to keep off filled.
            if unsafe { libc::sigismember(&self.before, signal) } == 1 {
                kept |= 1 << (signal - 1);
            }
        }
        [size_of::<u64>() as u32, kept as u32, (kept >> 32) as u32]
    }

    /// Takes the signal that ended a run, so that it does not end the next one too. `false` when it was another one.
    fn take(&self) -> bool {
        let [_, own] = signals();
        let at_once = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: a set and a time to read, and nobody asks for more of the signal.
        unsafe { libc::sigtimedwait(&own, std::ptr::null_mut(), &at_once) == STOPS }
    }
}

impl Drop for Stops {
    fn drop(&mut self) {
        // What another thread keeps off is for that one to say, and it goes with it.
        if !self.is_this_thread() {
            return;
        }
        self.take();
        // SAFETY: the set is what this thread had before.
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &self.before, std::ptr::null_mut()) };
    }
}

/// The machine, for as long as there is one.
#[derive(Clone)]
pub struct Raiser(Weak<OwnedFd>);

impl Raiser {
    pub fn raise(&self, to: &crate::bare::Interrupt) -> Result<()> {
        let Some(vm) = self.0.upgrade() else {
            return Ok(());
        };
        // At an edge. Whom it is for is in the address as on any computer.
        let message = Message {
            address: crate::bare::LOCAL_APIC
                | u64::from(to.destination) << 12
                | u64::from(to.goes_to_the_least_busy) << 3
                | u64::from(to.is_logical) << 2,
            data: u32::from(to.vector) | u32::from(to.goes_to_the_least_busy) << 8,
            flags: 0,
            device: 0,
            pad: [0; 12],
        };
        // SAFETY: the request takes the structure, and any thread may make it.
        unsafe { asked(vm.as_raw_fd(), SIGNAL_MSI, &raw const message as u64) }.map(drop)
    }
}

/// What all processors of a machine have together.
struct Shared<'a> {
    vm: Arc<OwnedFd>,
    stopper: Stopper,
    /// The page of a device's registers, and who answers there.
    registers: Mutex<Option<(u64, crate::bare::Registers<'a>)>>,
    memory: u64,
    _memory: PhantomData<&'a Pool>,
}

/// One processor of a machine.
pub struct Bare<'a> {
    // The page goes first: it is the processor's, and that is the machine's.
    page: Page,
    page_len: usize,
    vcpu: OwnedFd,
    index: u32,
    asked: Asked,
    counts: Counts,
    /// From its first run on. It runs in that thread alone.
    stops: Option<Stops>,
    /// The processors behind this one, which nobody asked for yet.
    others: Mutex<Vec<Bare<'a>>>,
    shared: Arc<Shared<'a>>,
}

// SAFETY: the page is a mapping that this value alone has, and KVM answers for a processor whichever thread asks.
unsafe impl Send for Bare<'_> {}

impl Drop for Bare<'_> {
    fn drop(&mut self) {
        *self.shared.stopper.of_one(self.index) = Runner::Over;
        // SAFETY: the mapping is this value's own.
        unsafe { self.page.unmap(self.page_len) };
    }
}

impl<'a> Bare<'a> {
    /// KVM has no way to tell of a fault that the code handles itself, which `watch` asks for.
    pub fn new(pool: &'a Pool, watch: Option<bool>, count: u32) -> Result<Self> {
        if watch.is_some() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "the host's KVM does not tell of the faults that the code handles itself",
            ));
        }
        let kvm = kvm()?;
        // SAFETY: the request takes a number.
        let most = unsafe { asked(kvm.as_raw_fd(), CHECK_EXTENSION, CAP_MAX_VCPUS)? };
        if i64::from(count) > most.max(1) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("the host's KVM has no more than {most} processors for a program"),
            ));
        }
        // SAFETY (each request below): it takes the number or the structure it is given.
        let vm = owned(unsafe { asked(kvm.as_raw_fd(), CREATE_VM, 0)? });
        take_room(&vm, pool.len())?;
        for (number, with) in [
            (CAP_SPLIT_IRQCHIP, 0),
            (CAP_USER_SPACE_MSR, MSR_UNKNOWN_OR_INVALID),
        ] {
            let has = unsafe { asked(kvm.as_raw_fd(), CHECK_EXTENSION, number.into())? };
            if has == 0 {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("the host's KVM is too old: it has no capability {number}"),
                ));
            }
            let on = Capability {
                number,
                flags: 0,
                with: [with, 0, 0, 0],
                pad: [0; 64],
            };
            unsafe { asked(vm.as_raw_fd(), ENABLE_CAP, &raw const on as u64)? };
        }
        let slot = Slot {
            slot: 0,
            flags: 0,
            at: 0,
            len: pool.len(),
            host: pool.address(0) as u64,
        };
        unsafe {
            asked(
                vm.as_raw_fd(),
                SET_USER_MEMORY_REGION,
                &raw const slot as u64,
            )?
        };
        let supported = supported(&kvm)?;
        let page_len = unsafe { asked(kvm.as_raw_fd(), GET_VCPU_MMAP_SIZE, 0)? } as usize;
        let shared = Arc::new(Shared {
            vm: Arc::new(vm),
            stopper: Stopper::of(count),
            registers: Mutex::new(None),
            memory: pool.len(),
            _memory: PhantomData,
        });
        let one = |index: u32| -> Result<Self> {
            // SAFETY: as above.
            let vcpu = owned(unsafe { asked(shared.vm.as_raw_fd(), CREATE_VCPU, index.into())? });
            let mut leaves = supported.clone();
            describe(&mut leaves, (index, count));
            unsafe { asked(vcpu.as_raw_fd(), SET_CPUID2, leaves.as_ptr() as u64)? };
            let page = Page::map(vcpu.as_raw_fd(), page_len)?;
            page.keep();
            Ok(Self {
                page,
                page_len,
                vcpu,
                index,
                asked: Asked::Nothing,
                counts: Counts::default(),
                stops: None,
                others: Mutex::default(),
                shared: Arc::clone(&shared),
            })
        };
        let first = one(0)?;
        // All are made before any runs. KVM has each but the first wait until another one has it begin.
        let others: Result<Vec<Self>> = (1..count).map(one).collect();
        *first.others.lock().unwrap_or_else(PoisonError::into_inner) = others?;
        Ok(first)
    }

    /// The processors behind the first, for whoever asks first.
    pub fn others(&self) -> Result<Vec<Self>> {
        let mut others = self.others.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(std::mem::take(&mut others))
    }

    pub fn stopper(&self) -> Result<Stopper> {
        Ok(self.shared.stopper.clone())
    }

    /// Has this thread be the one that runs the processor. `false` when it was to stop before.
    fn begins(&mut self) -> Result<bool> {
        if let Some(stops) = &self.stops {
            return match stops.is_this_thread() {
                true => Ok(true),
                false => Err(Error::other(
                    "a processor runs in one thread from its first run on",
                )),
            };
        }
        let stops = Stops::begin()?;
        let kept_off = stops.while_it_runs();
        // SAFETY: the request takes the structure.
        unsafe {
            asked(
                self.vcpu.as_raw_fd(),
                SET_SIGNAL_MASK,
                kept_off.as_ptr() as u64,
            )?
        };
        self.stops = Some(stops);
        // SAFETY: the call takes nothing.
        let thread = Runner::Thread(unsafe { libc::gettid() });
        let before = std::mem::replace(&mut *self.shared.stopper.of_one(self.index), thread);
        Ok(!matches!(before, Runner::None { is_stopped: true }))
    }

    pub fn memory(&self) -> u64 {
        self.shared.memory
    }

    pub fn answers(&mut self, page: u64, registers: crate::bare::Registers<'a>) -> Result<()> {
        let mut held = (self.shared.registers.lock()).unwrap_or_else(PoisonError::into_inner);
        *held = Some((page, registers));
        Ok(())
    }

    /// Answers for a device's registers when that is what the code left for. KVM does the rest of the instruction as the
    /// code goes on.
    fn registers(&mut self) -> bool {
        let page = self.page;
        let at = u64::from_le_bytes(page.bytes(REASON));
        let mut held = (self.shared.registers.lock()).unwrap_or_else(PoisonError::into_inner);
        let Some((device, registers)) = &mut *held else {
            return false;
        };
        let Some(place) = at.checked_sub(*device).filter(|at| *at < dsx_memory::PAGE) else {
            return false;
        };
        let is_write = page.bytes::<1>(REASON + 20) != [0];
        if is_write {
            let value = u32::from_le_bytes(page.bytes(REASON + 8));
            registers(place, Some(value));
        } else {
            let value = u64::from(registers(place, None));
            page.write(REASON + 8, &value.to_le_bytes());
        }
        true
    }

    pub fn raiser(&self) -> Raiser {
        Raiser(Arc::downgrade(&self.shared.vm))
    }

    /// Nothing is watched here.
    pub fn look_at(&mut self, _: &[(u64, u64)]) -> Result<()> {
        Err(Error::from(ErrorKind::Unsupported))
    }

    pub fn look_at_all(&mut self, _: bool) -> Result<()> {
        Err(Error::from(ErrorKind::Unsupported))
    }

    pub fn tell_steps(&mut self) -> Result<()> {
        Err(Error::from(ErrorKind::Unsupported))
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// KVM answers itself.
    pub fn leaves(&self) -> &BTreeMap<u32, u64> {
        static NONE: BTreeMap<u32, u64> = BTreeMap::new();
        &NONE
    }

    pub fn controller(&self) -> Option<Controller> {
        // Its registers are where they are in its own page.
        let mut page = [0u32; 0x400 / 4];
        // SAFETY: room for what the request writes.
        unsafe { asked(self.vcpu.as_raw_fd(), GET_LAPIC, page.as_mut_ptr() as u64) }.ok()?;
        Controller::of(|at| page.get(at / 4).copied())
    }

    pub fn start(&mut self, start: &Start) -> Result<()> {
        let mut state = State::default();
        // SAFETY: room for what the request writes.
        unsafe {
            asked(
                self.vcpu.as_raw_fd(),
                GET_SREGS,
                &raw mut state.sregs as u64,
            )?
        };
        let mut msrs = Vec::new();
        for (reg, value) in &start.registers {
            if let Some(msr) = state.set(*reg, *value)? {
                msrs.push(msr);
            }
        }
        let held = |table: Table| Held::new(table.base, table.limit);
        state.sregs.gdt = held(start.segments);
        state.sregs.idt = held(start.gates);
        let (selector, task) = start.task;
        state.sregs.tr = Segment::task(selector, task.base, task.limit.into());
        for msr in msrs {
            set_msrs(&self.vcpu, [msr])?;
        }
        self.page.begin_with(&state);
        Ok(())
    }

    pub fn run(&mut self) -> Result<Left> {
        if !self.begins()? {
            return Ok(Left::Interrupted);
        }
        loop {
            if let Some(left) = self.run_once()? {
                return Ok(left);
            }
        }
    }

    /// `None` when the code left for something that was seen to here.
    fn run_once(&mut self) -> Result<Option<Left>> {
        self.asked = Asked::Nothing;
        // SAFETY: the request takes nothing.
        match unsafe { asked(self.vcpu.as_raw_fd(), crate::compartment::RUN, 0) } {
            Ok(_) => {}
            Err(why) if why.kind() == ErrorKind::Interrupted => {
                if let Some(stops) = &self.stops {
                    stops.take();
                }
                return Ok(Some(Left::Interrupted));
            }
            // One that waited was told to begin just now.
            Err(why) if why.kind() == ErrorKind::WouldBlock => return Ok(None),
            Err(why) => {
                let why = format!("the host's KVM ended the run: {why}");
                return Ok(Some(Left::Broken(why)));
            }
        }
        let page = self.page;
        let reason = page.exit_reason();
        match reason {
            EXIT_IO => self.counts.ports += 1,
            EXIT_MMIO => self.counts.memory += 1,
            EXIT_RDMSR | EXIT_WRMSR => self.counts.registers += 1,
            _ => {}
        }
        if reason == EXIT_MMIO && self.registers() {
            return Ok(None);
        }
        Ok(Some(match reason {
            EXIT_HLT => Left::Halted,
            EXIT_IO => {
                let [is_write, len, port, port_high] = page.bytes::<4>(REASON);
                let port = u16::from_le_bytes([port, port_high]);
                let count = u32::from_le_bytes(page.bytes(REASON + 4));
                let at = u64::from_le_bytes(page.bytes(REASON + 8)) as usize;
                let whole = usize::from(len) * count as usize;
                if len > 4 || at.checked_add(whole).is_none_or(|end| end > self.page_len) {
                    let why = format!("a port of {len} bytes at {at}");
                    return Ok(Some(Left::Broken(why)));
                }
                if is_write == 0 {
                    // One that was never answered reads zeros. Of several at once the first is told, and
                    // all are answered with it.
                    page.fill(at, whole);
                    self.asked = Asked::Port(at, whole);
                    return Ok(Some(Left::PortRead { port, len }));
                }
                let mut value = [0; 4];
                page.read(at, &mut value[..len.into()]);
                let value = u32::from_le_bytes(value);
                Left::PortWrite { port, len, value }
            }
            EXIT_MMIO => Left::Missing {
                at: u64::from_le_bytes(page.bytes(REASON)),
                write: page.bytes::<1>(REASON + 20) != [0],
            },
            EXIT_RDMSR => {
                page.write(REASON + 16, &[0; 8]);
                self.asked = Asked::Register;
                Left::RegisterRead {
                    number: u32::from_le_bytes(page.bytes(REASON + 12)),
                }
            }
            EXIT_WRMSR => {
                self.asked = Asked::Register;
                Left::RegisterWrite {
                    number: u32::from_le_bytes(page.bytes(REASON + 12)),
                    value: u64::from_le_bytes(page.bytes(REASON + 16)),
                }
            }
            EXIT_SHUTDOWN => Left::Broken("a fault as the code went to a fault".into()),
            EXIT_FAIL_ENTRY => Left::Broken(format!(
                "the processor did not take the registers: {:#x}",
                u64::from_le_bytes(page.bytes(REASON))
            )),
            EXIT_INTERNAL_ERROR => Left::Broken(format!(
                "the host's KVM could not go on: {}",
                u32::from_le_bytes(page.bytes(REASON))
            )),
            other => Left::Broken(format!("the host's KVM says {other}")),
        }))
    }

    pub fn give(&mut self, value: u64) -> Result<()> {
        match self.asked {
            Asked::Port(at, len) => {
                let value = value.to_le_bytes();
                let all: Vec<u8> = value[..4].iter().copied().cycle().take(len).collect();
                self.page.write(at, &all);
            }
            Asked::Register => self.page.write(REASON + 16, &value.to_le_bytes()),
            Asked::Nothing => return Err(nothing_asked()),
        }
        Ok(())
    }

    pub fn refuse(&mut self) -> Result<()> {
        match self.asked {
            Asked::Register => self.page.write(REASON, &[1]),
            _ => return Err(nothing_asked()),
        }
        Ok(())
    }

    pub fn standing(&self) -> Result<Standing> {
        let state = self.page.state();
        Ok(Standing {
            at: state.regs.rip,
            stack: state.regs.rsp,
            flags: state.regs.rflags,
            result: state.regs.rax,
            given: [
                state.regs.rcx,
                state.regs.rdx,
                state.regs.r[0],
                state.regs.r[1],
            ],
            kept: [
                state.regs.rbx,
                state.regs.rbp,
                state.regs.rsi,
                state.regs.rdi,
                state.regs.r[4],
                state.regs.r[5],
                state.regs.r[6],
                state.regs.r[7],
            ],
            tables: state.sregs.cr3,
            modes: state.sregs.efer,
            fault: state.sregs.cr2,
            program: !state.in_kernel(),
        })
    }
}

fn nothing_asked() -> Error {
    Error::other("the code asked for nothing that could be answered so")
}

/// Changes what KVM says of a processor to what it says of the one here, but for what the code turns on,
/// which KVM adds itself: a count, a gap, and entries of ten words, the leaf, the one below it, flags,
/// four values, and room. KVM's own leaves are taken out, and it answers for one that is not there as a
/// processor does.
fn describe(leaves: &mut Vec<u32>, place: (u32, u32)) {
    /// How the processors lie together: of each of these two, the part of a core and that of the package.
    const TOGETHER: [u32; 2] = [0xB, 0x1F];
    let count = leaves[0] as usize;
    let mut own = Vec::with_capacity(count * 10);
    for entry in leaves[2..][..count * 10].chunks_exact(10) {
        if HYPERVISORS.contains(&entry[0]) || TOGETHER.contains(&entry[0]) && entry[1] != 0 {
            continue;
        }
        let values = [entry[3], entry[4], entry[5], entry[6]];
        let values = described(entry[0], entry[1], values, 0, place);
        own.extend_from_slice(&entry[..3]);
        own.extend(values);
        own.extend_from_slice(&entry[7..]);
        // KVM has the first part alone, with nothing in it.
        if TOGETHER.contains(&entry[0]) && entry[1] == 0 {
            own.extend([entry[0], 1, entry[2]]);
            own.extend(described(entry[0], 1, [0; 4], 0, place));
            own.extend_from_slice(&entry[7..]);
        }
    }
    leaves.truncate(2);
    leaves[0] = (own.len() / 10) as u32;
    leaves.extend(own);
}

impl State {
    /// Puts `value` into `reg`; what the registers here have no place for comes back.
    fn set(&mut self, reg: Reg, value: Value) -> Result<Option<Msr>> {
        let word = match value {
            Value::Segment(segment) => {
                let segment = Segment::from(segment);
                match reg {
                    Reg::Cs => self.sregs.cs = segment,
                    Reg::Ss => self.set_data(segment),
                    _ => return Err(no_place(reg)),
                }
                return Ok(None);
            }
            Value::Word(word) => word,
        };
        let regs = &mut self.regs;
        let into = match reg {
            Reg::Rax => &mut regs.rax,
            Reg::Rbx => &mut regs.rbx,
            Reg::Rcx => &mut regs.rcx,
            Reg::Rdx => &mut regs.rdx,
            Reg::Rsi => &mut regs.rsi,
            Reg::Rdi => &mut regs.rdi,
            Reg::Rsp => &mut regs.rsp,
            Reg::Rbp => &mut regs.rbp,
            Reg::R8 => &mut regs.r[0],
            Reg::R9 => &mut regs.r[1],
            Reg::Rip => &mut regs.rip,
            Reg::Rflags => &mut regs.rflags,
            Reg::Cr0 => &mut self.sregs.cr0,
            Reg::Cr3 => &mut self.sregs.cr3,
            Reg::Cr4 => &mut self.sregs.cr4,
            Reg::Efer => &mut self.sregs.efer,
            Reg::FsBase => &mut self.sregs.fs.base,
            Reg::GsBase => &mut self.sregs.gs.base,
            Reg::KernelGsBase => {
                return Ok(Some(Msr::new(crate::compartment::MSR_KERNEL_GS_BASE, word)))
            }
            other => return Err(no_place(other)),
        };
        *into = word;
        Ok(None)
    }

    /// The segments of data are all the stack's, and FS and GS keep where they begin.
    fn set_data(&mut self, segment: Segment) {
        let (fs, gs) = (self.sregs.fs.base, self.sregs.gs.base);
        self.sregs.ss = segment;
        self.sregs.ds = segment;
        self.sregs.es = segment;
        (self.sregs.fs, self.sregs.gs) = (segment, segment);
        (self.sregs.fs.base, self.sregs.gs.base) = (fs, gs);
    }
}

fn no_place(reg: Reg) -> Error {
    Error::other(format!("a kernel's start says nothing of {reg:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr24_every_leaf_the_host_has_is_said_but_the_hypervisors() {
        let mut leaves = vec![3, 0];
        leaves.extend([1, 0, 0, 5, 6, 1 << 31, 8, 0, 0, 0]);
        leaves.extend([0x4000_0000, 0, 0, 1, 2, 3, 4, 0, 0, 0]);
        leaves.extend([7, 0, 1, 1, 2, 3, 4, 0, 0, 0]);
        // Room that KVM left empty.
        leaves.extend([0; 20]);
        describe(&mut leaves, (0, 1));
        assert_eq!((leaves[0], leaves.len()), (2, 22));
        assert_eq!(leaves[2..9], [1, 0, 0, 5, 6 | 1 << 16, 0, 8]);
        assert_eq!(leaves[12..19], [7, 0, 1, 1, 2, 3, 4]);
    }

    #[test]
    fn x_fr24_a_segment_register_keeps_where_it_begins() {
        let mut state = State::default();
        let data = Value::Segment(crate::x86_64::RING3[1]);
        state.set(Reg::GsBase, Value::Word(0x1000)).unwrap();
        state.set(Reg::Ss, data).unwrap();
        assert_eq!(state.sregs.gs.base, 0x1000);
        assert!(state.set(Reg::Dr0, Value::Word(0)).is_err());
    }

    /// Whether the signal waits for this thread, and whether the thread keeps it off.
    fn waits_and_is_kept_off() -> (bool, bool) {
        let [mut waits, mut kept] = signals();
        // SAFETY: two sets to fill.
        unsafe {
            assert_eq!(libc::sigpending(&mut waits), 0);
            let none = std::ptr::null();
            assert_eq!(libc::pthread_sigmask(libc::SIG_BLOCK, none, &mut kept), 0);
            let has = |set| libc::sigismember(set, STOPS) == 1;
            (has(&waits), has(&kept))
        }
    }

    fn of_this_thread() -> Stopper {
        let stopper = Stopper::of(1);
        // SAFETY: the call takes nothing.
        *stopper.of_one(0) = Runner::Thread(unsafe { libc::gettid() });
        stopper
    }

    #[test]
    fn x_fr15_a_stop_is_for_every_processor_whether_it_runs_yet_or_not() {
        let stopper = Stopper::of(3);
        // One that runs in a thread that is over, and one that is gone.
        let ended = std::thread::spawn(|| {
            // SAFETY: the call takes nothing.
            Runner::Thread(unsafe { libc::gettid() })
        });
        *stopper.of_one(1) = ended.join().unwrap();
        *stopper.of_one(2) = Runner::Over;
        stopper.stop().unwrap();
        let first = stopper.of_one(0);
        assert!(matches!(*first, Runner::None { is_stopped: true }));
    }

    #[test]
    fn x_fr15_each_processor_is_told_how_all_lie_together() {
        // KVM has an empty first part, or several of them.
        for parts in [1, 3] {
            let mut leaves = vec![parts, 0];
            for part in 0..parts {
                leaves.extend([0xB, part, 1, 0, 0, 0, 0, 0, 0, 0]);
            }
            describe(&mut leaves, (2, 4));
            assert_eq!(leaves[0], 2);
            assert_eq!(leaves[2..9], [0xB, 0, 1, 0, 1, 0x100, 2]);
            assert_eq!(leaves[12..19], [0xB, 1, 1, 2, 4, 0x201, 2]);
        }
    }

    #[test]
    fn x_fr24_a_stop_waits_for_the_next_run_and_ends_one_alone() {
        assert_eq!(waits_and_is_kept_off(), (false, false));
        let stops = Stops::begin().unwrap();
        assert!(!stops.take(), "nobody asked yet");
        let stopper = of_this_thread();
        // From another thread, twice before the run that it is for.
        let asks = move || (stopper.stop().unwrap(), stopper.stop().unwrap());
        std::thread::spawn(asks).join().unwrap();
        assert_eq!(waits_and_is_kept_off(), (true, true));
        assert!(stops.take());
        assert!(!stops.take(), "the run after it goes on");
    }

    #[test]
    fn x_fr24_a_stopper_that_outlives_its_compartment_stops_nothing_and_leaves_nothing() {
        let stops = Stops::begin().unwrap();
        let stopper = of_this_thread();
        stopper.stop().unwrap();
        drop(stops);
        *stopper.of_one(0) = Runner::Over;
        stopper.stop().unwrap();
        assert_eq!(waits_and_is_kept_off(), (false, false));
    }

    #[test]
    fn x_fr24_a_run_lets_in_the_signal_of_a_stop_and_keeps_off_what_the_thread_keeps_off() {
        let [_, mut other] = signals();
        // SAFETY: a set of this test's, for this test's thread alone.
        unsafe {
            libc::sigaddset(&mut other, libc::SIGWINCH);
            libc::pthread_sigmask(libc::SIG_BLOCK, &other, std::ptr::null_mut());
        }
        let stops = Stops::begin().unwrap();
        let bit = |signal: libc::c_int| 1u32 << (signal - 1);
        assert_eq!(stops.while_it_runs(), [8, bit(libc::SIGWINCH), 0]);
        drop(stops);
        // It was kept off before, and is again.
        assert_eq!(waits_and_is_kept_off(), (false, true));
        // SAFETY: the set of above. The next test may be on this thread too.
        unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &other, std::ptr::null_mut()) };
    }
}
