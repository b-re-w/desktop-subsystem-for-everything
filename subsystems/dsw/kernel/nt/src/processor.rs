//! What the processor begins with as the kernel is entered, and its registers that no hypervisor knows.
//!
//! The kernel makes its own tables of segments and of gates soon after it begins. What is here is what
//! its loader leaves it with: the same segments, which are a part of the system's interface to its
//! programs, and no gate at all. A fault before the kernel has gates ends the start, and is told.

use crate::space::{Holds, Space, KERNEL};
use crate::symbols::Symbols;
use crate::Result;
use dsx_memory::{Access, PAGE};
use dsx_syscall::bare::{Start, Table};
use dsx_syscall::x86_64::{Reg, Segment, Value};

/// Where the kernel's own code and data are among the segments.
const CODE: Segment = Segment {
    selector: 0x10,
    attributes: 0xA09B,
};
const DATA: Segment = Segment {
    selector: 0x18,
    attributes: 0xC093,
};
/// The state segment, which is two entries long.
const TASK: u16 = 0x40;
const TASK_LEN: u16 = 104;

/// The segments, by their selectors: the kernel's code and data, a program's code of 32 bits, its data,
/// its code of 64 bits, the state segment, and the data of a program's thread of 32 bits.
fn segments(task: u64) -> [u64; 11] {
    let low =
        u64::from(TASK_LEN - 1) | (task & 0xFF_FFFF) << 16 | 0x89 << 40 | (task >> 24 & 0xFF) << 56;
    [
        0,
        0,
        0x0020_9B00_0000_0000,
        0x00CF_9300_0000_FFFF,
        0x00CF_FB00_0000_FFFF,
        0x00CF_F300_0000_FFFF,
        0x0020_FB00_0000_0000,
        0,
        low,
        task >> 32,
        0x0040_F300_0000_3C00,
    ]
}

/// PE, MP, ET, NE, WP, AM and PG: 64-bit code in pages whose rights hold for the kernel too.
const CR0: u64 = 0x8005_0033;
/// PAE, OSFXSR and OSXMMEXCPT. The kernel turns on what else the processor has.
const CR4: u64 = 0x620;
/// SCE, LME, LMA and NXE. The first lets programs call the kernel (`syscall`). The kernel only says where such calls go
/// and leaves it to the loader to turn them on: without it, the first call of the first program is an instruction that
/// the processor does not know.
const EFER: u64 = 1 | 1 << 8 | 1 << 10 | 1 << 11;

/// What is left of a stack for the function that is entered: room for its arguments in registers, and the
/// address it would return to, which is none.
pub const LEFT: u64 = 0x28;

/// Where the processor's own things lie together: its gates, its state, its segments, and the stack that
/// whoever comes from a program is on first. The kernel finds what else it keeps there by where the gates
/// are, so it is laid out as the kernel has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub len: u64,
    pub gates: u64,
    pub task: u64,
    pub segments: u64,
}

impl Area {
    /// As a kernel's own symbols say.
    pub fn of(symbols: &Symbols) -> Result<Area> {
        let layout = symbols.layout("_KPROCESSOR_DESCRIPTOR_AREA")?;
        let field = |name| layout.field(name).map(|at| at as u64);
        Ok(Area {
            len: layout.len as u64,
            gates: field("Idt")?,
            task: field("Tss")?,
            segments: field("Gdt")?,
        })
    }

    /// For code that asks for nothing there but the processor's own.
    pub const PLAIN: Area = Area {
        len: 2 * PAGE,
        gates: PAGE,
        task: 0x100,
        segments: 0,
    };
}

/// The processor as it stands at the function at `entry`, before it has a stack ([`enter`]).
pub fn start(space: &mut Space<'_>, area: &Area, entry: u64) -> Result<Start> {
    let at = space.take(area.len, PAGE, Holds::Processor)?;
    let whole = KERNEL + at;
    let [segments_at, task, gates] = [area.segments, area.task, area.gates].map(|one| whole + one);
    let words = segments(task);
    space.put(at + area.segments, &words.map(u64::to_le_bytes).concat())?;
    let mut state = [0; TASK_LEN as usize];
    // No stack for whoever comes from a program, since there is none, and no map of ports.
    state[102..104].copy_from_slice(&TASK_LEN.to_le_bytes());
    space.put(at + area.task, &state)?;
    space.map(whole, at, area.len, Access::READ_WRITE)?;
    let word = |reg, word| (reg, Value::Word(word));
    Ok(Start {
        registers: vec![
            word(Reg::Cr3, space.top()),
            word(Reg::Cr0, CR0),
            word(Reg::Cr4, CR4),
            word(Reg::Efer, EFER),
            (Reg::Cs, Value::Segment(CODE)),
            (Reg::Ss, Value::Segment(DATA)),
            // No interrupt comes before the kernel lets them in.
            word(Reg::Rflags, 2),
            word(Reg::Rip, entry),
        ],
        segments: Table {
            base: segments_at,
            limit: (words.len() * 8 - 1) as u16,
        },
        gates: Table {
            base: gates,
            limit: 256 * 16 - 1,
        },
        task: (
            TASK,
            Table {
                base: task,
                limit: TASK_LEN - 1,
            },
        ),
    })
}

/// Gives the function its first `argument`, and the stack that ends at `stack`.
pub fn enter(start: &mut Start, argument: u64, stack: u64) {
    let registers = [(Reg::Rcx, argument), (Reg::Rsp, stack - LEFT)];
    let registers = registers.map(|(reg, word)| (reg, Value::Word(word)));
    start.registers.extend(registers);
}

/// Has the kernel find what it keeps of the processor, which is at `at`, by GS.
pub fn keeps(start: &mut Start, at: u64) {
    let registers = [Reg::GsBase, Reg::KernelGsBase].map(|reg| (reg, Value::Word(at)));
    start.registers.extend(registers);
}

/// What a register that the host's hypervisor does not know says here. `None` where a processor has none,
/// and reading it is a fault.
///
/// Only those are here that every processor of the kind has and whose answer says nothing that is not
/// so.
pub fn register(number: u32) -> Option<u64> {
    match number {
        // Which platform it is, and the number of its microcode, which the host alone changes.
        0x17 | 0x8B => Some(0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_memory::Pool;

    #[test]
    fn w_fr1_the_processor_begins_with_the_segments_of_the_system_and_no_gates() {
        let memory = Pool::create(16 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let mut start = start(&mut space, &Area::PLAIN, KERNEL + 0x1234).unwrap();
        enter(&mut start, 7, KERNEL + 0x9000);
        let (selector, task) = start.task;
        let mut words = [0; 16];
        let at = space.find(start.segments.base + u64::from(selector));
        memory.read(at.unwrap().unwrap(), &mut words).unwrap();
        let word = |at: usize| u64::from_le_bytes(words[at..at + 8].try_into().unwrap());
        let (low, high) = (word(0), word(8));
        let base = low >> 16 & 0xFF_FFFF | (low >> 56) << 24 | high << 32;
        assert_eq!((base, low & 0xFFFF), (task.base, task.limit.into()));
        assert!(space.find(start.gates.base + 0xFFF).unwrap().is_some());
        // As after a call: 8 beside a multiple of 16.
        let stack = start.registers.iter().find(|(reg, _)| *reg == Reg::Rsp);
        assert_eq!(stack.unwrap().1, Value::Word(KERNEL + 0x9000 - 0x28));
    }

    #[test]
    fn x_fr24_a_register_that_no_processor_has_is_none() {
        assert_eq!(register(0x8B), Some(0));
        assert_eq!(register(0x4000_0000), None);
    }
}
