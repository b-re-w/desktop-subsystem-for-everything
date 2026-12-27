//! The compartment of a kernel that brings its own page tables, before it has any process: the guest
//! kernel's process runs the kernel's start and its own threads here.
//!
//! The kernels that are built for a host process need none: their code is the host's own
//! (`dsx/kernel`). One that is run as its maker built it, DSW's, does what only the most privileged
//! code may, so all of it runs in compartments: a program's calls in the program's
//! ([`crate::compartment`]), and what is no program's in this one. It is one processor whose memory is
//! the pool, and nothing is in the way of the kernel's own tables, segments and gates. What leaves
//! it is what no memory answers: a port, a register of the processor's that the hypervisor does not
//! know, an address where nothing is. There is no device among them.
//!
//! The processor is described as the host's own, with three differences that are true of it: it is
//! alone, it runs under a hypervisor, whose name is the one that is given, and it can do only what that
//! hypervisor lets it.

use crate::x86_64::{Reg, Value};

#[cfg(all(
    target_arch = "x86_64",
    any(windows, all(target_os = "linux", feature = "compartment-on-linux"))
))]
#[path = "bare_machine.rs"]
mod machine;
#[cfg(all(
    target_arch = "x86_64",
    any(windows, all(target_os = "linux", feature = "compartment-on-linux"))
))]
pub use machine::{ticks, Bare, Stopper};

/// Where a table of the processor's is, and its last byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    pub base: u64,
    pub limit: u16,
}

/// What the processor begins with.
#[derive(Debug, Clone)]
pub struct Start {
    pub registers: Vec<(Reg, Value)>,
    /// The table of segments, and that of gates.
    pub segments: Table,
    pub gates: Table,
    /// The state segment: its selector, where it is, and its last byte.
    pub task: (u16, Table),
}

/// Why the code left the compartment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// The processor said `hlt`, on a host that tells of it. Where the hypervisor keeps the processor's
    /// interrupt controller, a processor with nothing to do sleeps in the host until something comes
    /// for it, and the run goes on.
    Halted,
    /// It read a port, `len` bytes of it. [`Bare::give`] is the answer.
    PortRead { port: u16, len: u8 },
    /// It wrote to a port.
    PortWrite { port: u16, len: u8, value: u32 },
    /// It read a register that the hypervisor does not know. [`Bare::give`] is the answer, or
    /// [`Bare::refuse`].
    RegisterRead { number: u32 },
    /// It wrote one. [`Bare::refuse`] says that there is none.
    RegisterWrite { number: u32, value: u64 },
    /// It made a fault, where they are watched for ([`Bare::watching`]). It stands there still, and the next
    /// run goes on to its own handler.
    Fault(Fault),
    /// It went on to the instruction at `at`, where each is told of ([`Bare::watching`]).
    Step { at: u64 },
    /// It is about to touch the byte `at` of the memory that is looked at ([`Bare::look_at`]), with the
    /// instruction at `from`. The next run has it do so.
    Touch { at: u64, write: bool, from: u64 },
    /// It reached for memory where the compartment has none.
    Missing { at: u64, write: bool },
    /// Whoever runs it was interrupted ([`Error`]'s kind of the same name).
    Interrupted,
    /// The processor cannot go on, in the words of the host.
    Broken(String),
}

/// A fault that the code made, which went on to the code's own handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    /// Its number, and the code that some have.
    pub vector: u8,
    pub code: u32,
    /// What a page fault was at.
    pub address: u64,
    /// The instruction that made it.
    pub at: u64,
}

/// How often the code left the compartment so far, by why.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// It asked what the processor is.
    pub cpuid: u64,
    /// It reached for memory that it did not have yet, or that is not there.
    pub memory: u64,
    pub ports: u64,
    /// It used a register that the hypervisor does not know.
    pub registers: u64,
    /// It made a fault, where they are watched for.
    pub faults: u64,
}

/// The processor's own interrupt controller, as a report has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Controller {
    /// Its register of whether it is on (bit 8).
    pub on: u32,
    /// What its timer does when it ends, what it began with, and what is left.
    pub timer: u32,
    pub begun: u32,
    pub left: u32,
}

/// The registers of the processor, as a report has them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    pub at: u64,
    pub stack: u64,
    pub flags: u64,
    /// The first argument and the result of a function.
    pub result: u64,
    /// The first four of a function on Windows: rcx, rdx, r8 and r9.
    pub given: [u64; 4],
    /// Those that a function there leaves as they were: rbx, rbp, rsi, rdi and r12 to r15.
    pub kept: [u64; 8],
    pub tables: u64,
    /// The last address that a page fault was at.
    pub fault: u64,
    /// The code runs with a program's rights.
    pub program: bool,
}

/// Where a processor has its own interrupt controller as it starts. The hypervisor answers there.
pub const LOCAL_APIC: u64 = 0xFEE0_0000;

/// The first of the leaves in which a hypervisor says what it is.
#[cfg_attr(
    not(all(
        target_arch = "x86_64",
        any(windows, all(target_os = "linux", feature = "compartment-on-linux"))
    )),
    allow(dead_code)
)]
const HYPERVISOR: u32 = 0x4000_0000;

/// What `cpuid` says of the one processor of such a compartment, for the four `values` that the
/// host's hypervisor says for the leaf: eax, ebx, ecx and edx. `on` is what the code turned on (CR4), of which two bits
/// say.
// It is the same on every host, and used on those that make such a compartment.
#[cfg_attr(
    not(all(
        target_arch = "x86_64",
        any(windows, all(target_os = "linux", feature = "compartment-on-linux"))
    )),
    allow(dead_code)
)]
fn described(leaf: u32, subleaf: u32, values: [u32; 4], name: &[u8; 12], on: u64) -> [u32; 4] {
    let [eax, ebx, ecx, edx] = values;
    let word = |at: usize| u32::from_le_bytes([name[at], name[at + 1], name[at + 2], name[at + 3]]);
    let follows =
        |word: u32, bit: u32, of: u32| word & !(1 << bit) | ((on >> of & 1) as u32) << bit;
    match (leaf, subleaf) {
        // One processor, the first, and a hypervisor under it. Whether the extended state is on is the
        // code's own to turn on, and so is the use of protection keys.
        (1, _) => [
            eax,
            (ebx & 0xFFFF) | 1 << 16,
            follows(ecx | 1 << 31, 27, 18),
            edx,
        ],
        (7, 0) => [eax, ebx, follows(ecx, 4, 22), edx],
        // The caches are shared with no other processor.
        (4, _) => [eax & 0x3FFF, ebx, ecx, edx],
        // A core of one thread, and a package of one core.
        (0xB | 0x1F, 0) => [0, 1, 0x100, 0],
        (0xB | 0x1F, 1) => [0, 1, 0x201, 0],
        (0xB | 0x1F, _) => [0, 0, subleaf & 0xFF, 0],
        // It has a name, and no interface that others know.
        (HYPERVISOR, _) => [HYPERVISOR, word(0), word(4), word(8)],
        (0x4000_0001..=0x4FFF_FFFF, _) => [0; 4],
        // The same in AMD's words.
        (0x8000_0008, _) => [eax, ebx, ecx & 0xFFFF_0000, edx],
        (0x8000_001E, _) => [0, ebx & 0xFFFF_0000, 0, 0],
        (0x8000_0026, _) => [0; 4],
        _ => values,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr24_the_one_processor_is_the_hosts_and_says_that_a_hypervisor_is_there() {
        let name = b"DSX DSX DSX ";
        let all = [u32::MAX; 4];
        let [eax, ebx, ecx, edx] = described(1, 0, [7, 0x1234_5678, 1 << 5, 9], name, 0);
        assert_eq!((eax, edx), (7, 9));
        assert_eq!(ebx, 0x0001_5678);
        assert_eq!(ecx, 1 << 31 | 1 << 5);
        let [last, a, b, c] = described(HYPERVISOR, 0, all, name, 0);
        assert_eq!(last, HYPERVISOR);
        assert_eq!([a, b, c].map(u32::to_le_bytes).concat(), name);
        assert_eq!(described(HYPERVISOR + 1, 0, all, name, 0), [0; 4]);
        // A processor alone in its core, which is alone in its package.
        assert_eq!(described(0xB, 0, all, name, 0)[1], 1);
        assert_eq!(described(0xB, 1, all, name, 0)[2] >> 8, 2);
        assert_eq!(described(0xB, 2, all, name, 0), [0, 0, 2, 0]);
        // What it can do is the host's, and what is turned on is the code's.
        assert_eq!(described(7, 1, all, name, 0), all);
        let keys = 1 << 4;
        assert_eq!(described(7, 0, all, name, 0)[2], !keys);
        assert_eq!(described(7, 0, all, name, 1 << 22)[2], u32::MAX);
        let extended = 1 << 27;
        assert_eq!(described(1, 0, all, name, 0)[2] & extended, 0);
        assert_eq!(
            described(1, 0, [0; 4], name, 1 << 18)[2] & extended,
            extended
        );
    }
}
