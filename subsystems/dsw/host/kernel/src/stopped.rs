//! Where the kernel stopped, by the names its maker gives its places, for whoever looks into it.

use dsw_nt::handed::empty;
use dsw_nt::space::{self, KERNEL};
use dsw_nt::start::Ready;
use dsw_nt::symbols::{name_of, Symbols};
use dsx_memory::Pool;
use dsx_syscall::bare::{Fault, Standing};
use dsx_syscall::x86_64::{Reg, Value};

/// How much of the stack is looked at for where the code came from.
const WORDS: u64 = 128;

/// The place `at` as `library+distance`, and by its name when it is the kernel's. `None` when no library
/// is there.
fn place(ready: &Ready, symbols: &[u8], at: u64) -> Option<String> {
    let libraries = ready.linked.libraries.iter().enumerate();
    let (index, one) = libraries
        .into_iter()
        .find(|(_, one)| (one.base..one.base + u64::from(one.len)).contains(&at))?;
    let inside = (at - one.base) as u32;
    let mut said = format!("{}+{inside:#x}", one.name);
    if let Some((name, more)) = (index == 0)
        .then(|| name_of(symbols, &one.sections, inside))
        .flatten()
    {
        said += &format!(" ({name}+{more:#x})");
    }
    Some(said)
}

/// What is at the address `at`: a library, or what the start put there.
fn region(ready: &Ready, symbols: &[u8], at: u64) -> String {
    let taken = |at: u64| {
        let place = at.checked_sub(KERNEL)?;
        let mut taken = ready.taken.iter();
        let one = taken.find(|one| (one.at..one.at + one.len).contains(&place))?;
        let begins = KERNEL + one.at;
        Some(format!(
            "{}+{:#x} of what begins at {begins:#x}",
            one.holds.name(),
            at - begins
        ))
    };
    let known = place(ready, symbols, at).or_else(|| taken(at));
    known.unwrap_or_else(|| "nothing of the start's".to_owned())
}

/// A fault in words.
fn fault(ready: &Ready, symbols: &[u8], fault: &Fault) -> String {
    const PAGE_FAULT: u8 = 14;
    let from = region(ready, symbols, fault.at);
    let mut said = format!("fault {} (code {:#x}) at {from}", fault.vector, fault.code);
    if fault.vector == PAGE_FAULT {
        let bit = |bit: u32| fault.code >> bit & 1 != 0;
        let did = match (bit(1), bit(4)) {
            (true, _) => "wrote to",
            (_, true) => "ran",
            _ => "read",
        };
        let why = if bit(0) {
            "which it may not"
        } else {
            "where no page is"
        };
        let what = region(ready, symbols, fault.address);
        said += &format!(": it {did} {:#x}, {why}: {what}", fault.address);
    }
    said
}

/// Says what is known of a processor that stands and of its last `faults`, and gives where it does.
pub fn told(
    ready: &Ready,
    symbols: &[u8],
    memory: &Pool,
    standing: &Standing,
    faults: &[Fault],
) -> String {
    for one in faults {
        println!("{}", fault(ready, symbols, one));
    }
    let read = |at: u64| space::read(memory, standing.tables, at);
    println!(
        "stands at {:#x}, stack {:#x}, flags {:#x}, rax {:#x}, tables {:#x}, last fault at {:#x}",
        standing.at,
        standing.stack,
        standing.flags,
        standing.result,
        standing.tables,
        standing.fault
    );
    // Not every one of these is a caller: a word on the stack may have been left by code that returned.
    for index in 0..WORDS {
        let at = standing.stack.wrapping_add(index * 8);
        if let Some(said) = read(at).and_then(|word| place(ready, symbols, word)) {
            println!("  stack+{:#x}: {said}", index * 8);
        }
    }
    if let Ok(known) = Symbols::read(symbols) {
        let block = ready.start.registers.iter().rev();
        let block = block.into_iter().find_map(|(reg, value)| match value {
            Value::Word(word) if *reg == Reg::Rcx => Some(*word),
            _ => None,
        });
        let names = empty(&known, &read, block.unwrap_or(0));
        println!("empty in what was handed: {}", names.join(", "));
    }
    place(ready, symbols, standing.at).unwrap_or_else(|| format!("{:#x}", standing.at))
}
