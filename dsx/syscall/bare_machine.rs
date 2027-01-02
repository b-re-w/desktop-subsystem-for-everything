//! The compartment itself, on a host that can make one ([`crate::bare`]).

use super::{Controller, Counts, Interrupt, Left, SeenTo, Standing, Start, LOCAL_APIC};
use dsx_memory::Pool;
use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::time::Duration;

#[cfg(target_os = "linux")]
#[path = "bare.linuxX64.rs"]
mod host;
#[cfg(windows)]
#[path = "bare.mingwX64.rs"]
mod host;

/// How many ticks the processor's own counter has in a second. `None` when the host does not say.
pub fn ticks() -> Option<u64> {
    host::ticks().ok().filter(|ticks| *ticks != 0)
}

/// A page of a device's registers ([`Bare::answers`]): what is read at a place in it, or what is written there, which is
/// answered by nothing. Each is a word of 32 bits, as the devices have them that are read and written so.
pub type Registers<'a> = Box<dyn FnMut(u64, Option<u32>) -> u32 + Send + 'a>;

/// How many processors a compartment may have here, for a computer with as many as the host.
pub fn most_processors() -> u32 {
    /// The numbers that a processor's own interrupt controller has for one, without the last, which is for all.
    const NUMBERS: usize = 255;
    std::thread::available_parallelism().map_or(1, |count| count.get().min(NUMBERS) as u32)
}

/// Stops a compartment's run from another thread ([`Bare::stopper`]). It may outlive the compartment.
#[derive(Clone)]
pub struct Stopper(host::Stopper);

impl Stopper {
    /// Has the run of each processor end with [`Left::Interrupted`], or the next one when none is going on. The one after it
    /// goes on where the code stood.
    pub fn stop(&self) -> Result<()> {
        self.0.stop()
    }

    /// How long the processors ran so far, all together: a guest that waits runs for none of the time. `None` where the host
    /// does not say. Those whose threads have ended may not be counted any more.
    pub fn ran(&self) -> Option<Duration> {
        self.0.ran()
    }

    /// What the host's hypervisor saw to itself so far, without the processors leaving for it. Nothing where the host does
    /// not say, and when the compartment is gone.
    pub fn seen_to(&self) -> Vec<SeenTo> {
        self.0.seen_to()
    }
}

/// Interrupts a compartment's processor from another thread ([`Bare::raiser`]), as a device does. It may outlive the
/// compartment.
#[derive(Clone)]
pub struct Raiser(host::Raiser);

impl Raiser {
    /// The interrupt comes to the processor that it is for, once and as soon as the code lets it in. A processor that waits
    /// goes on with it. Nothing happens to one that has not turned its interrupt controller on, and when the
    /// compartment is gone.
    pub fn raise(&self, interrupt: &Interrupt) -> Result<()> {
        self.0.raise(interrupt)
    }
}

/// A processor of a compartment that has the whole of a pool as its memory. The compartment goes with its last one.
pub struct Bare<'a> {
    host: host::Bare<'a>,
}

impl<'a> Bare<'a> {
    /// One whose memory is `pool`, from address 0. Nothing of the pool is taken for it: what is not there yet comes as the code reaches for it.
    pub fn new(pool: &'a Pool) -> Result<Self> {
        Self::made(pool, None, 1)
    }

    /// As [`Bare::new`], the first of `count` processors. The others are [`Bare::others`]. An error of the kind
    /// [`std::io::ErrorKind::Unsupported`] where the host has no way for so many.
    pub fn first_of(pool: &'a Pool, count: u32) -> Result<Self> {
        Self::made(pool, None, count)
    }

    /// The processors behind the first one of this compartment, for a thread each. A run of one begins only when the code of
    /// another has it begin, as on any computer: by its interrupt controller.
    pub fn others(&self) -> Result<Vec<Self>> {
        let others = self.host.others()?.into_iter();
        Ok(others.map(|host| Self { host }).collect())
    }

    /// As [`Bare::new`], with a run ending at every fault of the code ([`Left::Fault`]), for whoever looks
    /// into it, and with `steps` after every instruction ([`Left::Step`]), but not in the code's own handler
    /// of a fault. An error of the kind
    /// [`std::io::ErrorKind::Unsupported`] where the host has no way for it.
    pub fn watching(pool: &'a Pool, steps: bool) -> Result<Self> {
        Self::made(pool, Some(steps), 1)
    }

    fn made(pool: &'a Pool, watch: Option<bool>, count: u32) -> Result<Self> {
        if pool.len() > LOCAL_APIC {
            return Err(Error::other(
                "the guest's memory reaches the address of the processor's own interrupt controller",
            ));
        }
        Ok(Self {
            host: host::Bare::new(pool, watch, count)?,
        })
    }

    /// Has `registers` answer from here on for the page at `page`, which is behind the end of the memory. The code reads and
    /// writes there as on any computer, and a run goes on by itself. There is one such page at most.
    pub fn answers(&mut self, page: u64, registers: Registers<'a>) -> Result<()> {
        if page % dsx_memory::PAGE != 0 || page < self.host.memory() {
            return Err(Error::other(format!(
                "a device's registers at {page:#x} are not a page behind the memory"
            )));
        }
        self.host.answers(page, registers)
    }

    /// What stops its run from another thread. An error of the kind [`std::io::ErrorKind::Unsupported`] on a
    /// host that has no way for it here.
    pub fn stopper(&self) -> Result<Stopper> {
        self.host.stopper().map(Stopper)
    }

    /// What interrupts its processor from another thread.
    pub fn raiser(&self) -> Raiser {
        Raiser(self.host.raiser())
    }

    pub fn counts(&self) -> Counts {
        self.host.counts()
    }

    /// How often it left to ask what it is, by the number of what it asked for (`cpuid`). Nothing on a host where the
    /// hypervisor answers all of that.
    pub fn leaves(&self) -> &BTreeMap<u32, u64> {
        self.host.leaves()
    }

    /// The processor's own interrupt controller. `None` on a host that does not tell.
    pub fn controller(&self) -> Option<Controller> {
        self.host.controller()
    }

    /// Has a run end whenever the code touches a page of these `stretches` of memory, each its first byte and
    /// its length ([`Left::Touch`]). Only for a compartment that is watched ([`Bare::watching`]).
    pub fn look_at(&mut self, stretches: &[(u64, u64)]) -> Result<()> {
        self.host.look_at(stretches)
    }

    /// As [`Bare::look_at`] for all of memory, the code itself among it, or with `false` for none from here on. It
    /// is for a few instructions: each ends the run several times, and once more when it is done ([`Left::Step`]).
    /// The code's time stands still between those.
    pub fn look_at_all(&mut self, all: bool) -> Result<()> {
        self.host.look_at_all(all)
    }

    /// Has a run end after every instruction from here on, and no more where the code touches memory. Only for
    /// a compartment that is watched ([`Bare::watching`]).
    pub fn tell_steps(&mut self) -> Result<()> {
        self.host.tell_steps()
    }

    pub fn start(&mut self, start: &Start) -> Result<()> {
        self.host.start(start)
    }

    /// Runs the code until it leaves. A read that was not answered reads zeros.
    pub fn run(&mut self) -> Result<Left> {
        self.host.run()
    }

    /// Answers the read that the last run ended with.
    pub fn give(&mut self, value: u64) -> Result<()> {
        self.host.give(value)
    }

    /// Has the instruction that the last run ended with fail, as one does for a register that a
    /// processor has not.
    pub fn refuse(&mut self) -> Result<()> {
        self.host.refuse()
    }

    pub fn standing(&self) -> Result<Standing> {
        self.host.standing()
    }
}

/// On every host that makes one.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bare::Table;
    use crate::x86_64::{Reg, Segment, Value};
    use dsx_memory::PAGE;

    // Where the test's things lie in memory, whose addresses are its own places.
    const CODE: u64 = PAGE;
    const SEGMENTS: u64 = 3 * PAGE;
    const TASK: u64 = SEGMENTS + 0x800;
    const GATES: u64 = 4 * PAGE;
    const TABLES: u64 = 5 * PAGE;
    const STACK: u64 = 9 * PAGE;
    const TASK_LEN: u16 = 104;

    /// Memory with `code` of 64 bits in it, and how a processor begins with that.
    fn with(code: &[u8]) -> (Pool, Start) {
        with_memory(1 << 20, code)
    }

    /// The same with `len` bytes of memory, of which only the first MiB is there. Each address up to 1 GiB is its place.
    pub(super) fn with_memory(len: u64, code: &[u8]) -> (Pool, Start) {
        let pool = Pool::create(len).unwrap();
        pool.commit(0, 1 << 20).unwrap();
        let word = |at: u64, word: u64| pool.write(at, &word.to_le_bytes()).unwrap();
        // The third table has pieces of 2 MiB.
        word(TABLES, (TABLES + PAGE) | 3);
        word(TABLES + PAGE, (TABLES + 2 * PAGE) | 3);
        (0..512).for_each(|piece| word(TABLES + 2 * PAGE + piece * 8, piece << 21 | 0x83));
        word(SEGMENTS + 0x10, 0x0020_9B00_0000_0000);
        word(SEGMENTS + 0x18, 0x00CF_9300_0000_FFFF);
        let task = u64::from(TASK_LEN - 1) | TASK << 16 | 0x89 << 40;
        word(SEGMENTS + 0x20, task);
        pool.write(CODE, code).unwrap();
        let value = |reg, word| (reg, Value::Word(word));
        let segment = |selector, attributes| {
            Value::Segment(Segment {
                selector,
                attributes,
            })
        };
        let table = |base, limit| Table { base, limit };
        let start = Start {
            registers: vec![
                value(Reg::Cr3, TABLES),
                value(Reg::Cr0, 0x8005_0033),
                value(Reg::Cr4, 0x620),
                value(Reg::Efer, 1 | 1 << 8 | 1 << 10 | 1 << 11),
                (Reg::Cs, segment(0x10, 0xA09B)),
                (Reg::Ss, segment(0x18, 0xC093)),
                value(Reg::Rflags, 2),
                value(Reg::Rip, CODE),
                value(Reg::Rsp, STACK),
            ],
            segments: table(SEGMENTS, 0x2F),
            gates: table(GATES, 256 * 16 - 1),
            task: (0x20, table(TASK, TASK_LEN - 1)),
        };
        (pool, start)
    }

    #[test]
    #[ignore = "needs a hypervisor of the host's"]
    fn x_fr24_every_register_is_told_as_the_code_left_it_and_an_answer_changes_only_its_own() {
        let mut code = Vec::new();
        // `mov` of a number of 32 bits to each of the sixteen but the stack's: its number, and 0x1000.
        for number in (0u8..16).filter(|number| *number != 4) {
            code.extend([0x40 | number >> 3, 0xB8 | number & 7]);
            code.extend((0x1000 + u32::from(number)).to_le_bytes());
        }
        // `in eax, 0x80`, `out 0x81, eax`.
        code.extend([0xE5, 0x80]);
        let behind = CODE + code.len() as u64;
        code.extend([0xE7, 0x81]);
        let (pool, start) = with(&code);
        let mut bare = Bare::new(&pool).unwrap();
        bare.start(&start).unwrap();
        assert_eq!(bare.run().unwrap(), Left::PortRead { port: 0x80, len: 4 });
        let stands = bare.standing().unwrap();
        let word = |number: u64| 0x1000 + number;
        assert_eq!((stands.result, stands.stack), (word(0), STACK));
        // By their numbers: rcx, rdx, r8 and r9; and rbx, rbp, rsi, rdi and r12 to r15.
        assert_eq!(stands.given, [1, 2, 8, 9].map(word));
        assert_eq!(stands.kept, [3, 5, 6, 7, 12, 13, 14, 15].map(word));
        assert_eq!((stands.tables, stands.fault), (TABLES, 0));
        assert_eq!(stands.modes & 0xD01, 0xD01);
        assert!(!stands.program);

        bare.give(0xFEDC_BA98).unwrap();
        let wrote = Left::PortWrite {
            port: 0x81,
            len: 4,
            value: 0xFEDC_BA98,
        };
        assert_eq!(bare.run().unwrap(), wrote);
        let after = bare.standing().unwrap();
        assert_eq!(after.result, 0xFEDC_BA98);
        // Some hosts say where the code goes on, and others where it stands.
        assert!((behind..=behind + 2).contains(&after.at), "{after:#x?}");
        assert_eq!((after.given, after.kept), (stands.given, stands.kept));
    }

    #[test]
    #[ignore = "needs a hypervisor of the host's"]
    fn x_fr24_code_that_goes_on_for_ever_is_stopped_from_another_thread_and_goes_on_again() {
        // `inc dword ptr [0x2000]`, and back to it.
        const COUNT: u64 = 2 * PAGE;
        let (pool, start) = with(&[0xFF, 0x04, 0x25, 0, 0x20, 0, 0, 0xEB, 0xF7]);
        let counted = || {
            let mut count = [0; 4];
            pool.read(COUNT, &mut count).unwrap();
            u32::from_le_bytes(count)
        };
        let mut bare = Bare::new(&pool).unwrap();
        bare.start(&start).unwrap();
        let stopper = bare.stopper().unwrap();
        for round in 0..100 {
            // Before the run as well as in it, and never lost between the two.
            let stopper = stopper.clone();
            let before = counted();
            let asks = std::thread::spawn(move || stopper.stop().unwrap());
            assert_eq!(bare.run().unwrap(), Left::Interrupted, "round {round}");
            asks.join().unwrap();
            let at = bare.standing().unwrap().at;
            assert!([CODE, CODE + 7].contains(&at), "{at:#x}");
            assert!(counted() >= before);
        }
        assert_ne!(counted(), 0);
        drop(bare);
        // Nothing is there to stop.
        stopper.stop().unwrap();
    }

    /// Has the address of the processors' interrupt controllers lead there.
    fn has_controller(pool: &Pool) {
        // The fourth GiB begins with a table of its own, whose piece of 2 MiB is at the controller. It is not kept in a cache.
        let word = |at: u64, word: u64| pool.write(at, &word.to_le_bytes()).unwrap();
        let more = TABLES + 3 * PAGE;
        word(TABLES + PAGE + 3 * 8, more | 3);
        let piece = LOCAL_APIC >> 21 & 511;
        word(more + piece * 8, LOCAL_APIC | 0x9B);
    }

    /// `mov dword ptr [rdi + place], value` for each of these, where `edi` has the address of the controllers first.
    fn tells_controller(all: &[(u32, u32)]) -> Vec<u8> {
        let mut code = vec![0xBF];
        code.extend((LOCAL_APIC as u32).to_le_bytes());
        for (place, value) in all {
            code.extend([0xC7, 0x87]);
            code.extend(place.to_le_bytes());
            code.extend(value.to_le_bytes());
        }
        code
    }

    /// A kernel has its other processors begin by what it writes to its interrupt controller, as on any computer: each
    /// begins in the mode of old, at the page that it is told. Until then it does nothing, and all of them are stopped
    /// together.
    #[test]
    #[ignore = "needs a hypervisor of the host's"]
    fn x_fr15_a_second_processor_begins_where_the_first_has_it_begin() {
        const BEGINS: u64 = 10 * PAGE;
        // It is turned on, and tells number 1 to be as new and to begin at that page.
        let mut code = tells_controller(&[
            (0xF0, 0x1FF),
            (0x310, 1 << 24),
            (0x300, 0x4500),
            (0x300, 0x4600 | (BEGINS / PAGE) as u32),
        ]);
        // `hlt`, for good.
        code.extend([0xF4, 0xEB, 0xFD]);
        let (pool, start) = with(&code);
        has_controller(&pool);
        // With 16 bits: `mov al, 7`, `out 0x80, al`, `hlt`, for good.
        let second = [0xB0, 7, 0xE6, 0x80, 0xF4, 0xEB, 0xFD];
        pool.write(BEGINS, &second).unwrap();
        let mut first = Bare::first_of(&pool, 2).unwrap();
        first.start(&start).unwrap();
        let stopper = first.stopper().unwrap();
        let mut second = first.others().unwrap().pop().unwrap();
        std::thread::scope(|threads| {
            let runs = threads.spawn(|| first.run().unwrap());
            let began = second.run().unwrap();
            stopper.stop().unwrap();
            assert_eq!(runs.join().unwrap(), Left::Interrupted);
            let wrote = Left::PortWrite {
                port: 0x80,
                len: 1,
                value: 7,
            };
            assert_eq!(began, wrote);
            assert_eq!(second.run().unwrap(), Left::Interrupted);
        });
    }

    #[test]
    #[ignore = "needs a hypervisor of the host's"]
    fn x_nfr4_the_processors_interrupt_controller_says_what_its_timer_does() {
        // The timer kept off with the number 0x40 and 1000 to count, and `out 0x81, al`.
        let mut code = tells_controller(&[(0xF0, 0x1FF), (0x320, 0x1_0040), (0x380, 1000)]);
        code.extend([0xE6, 0x81]);
        let (pool, start) = with(&code);
        has_controller(&pool);
        let mut bare = Bare::new(&pool).unwrap();
        bare.start(&start).unwrap();
        assert!(matches!(
            bare.run().unwrap(),
            Left::PortWrite { port: 0x81, .. }
        ));
        let told = match bare.controller() {
            // A Windows from before this call does not tell.
            None if cfg!(windows) => return,
            told => told.unwrap(),
        };
        assert_eq!((told.on, told.timer, told.begun), (0x1FF, 0x1_0040, 1000));
        assert!(told.left <= 1000);
    }
}
