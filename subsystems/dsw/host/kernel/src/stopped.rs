//! Where the kernel stopped, by the names its maker gives its places, for whoever looks into it.

use dsw_nt::handed::empty;
use dsw_nt::space::{self, KERNEL};
use dsw_nt::start::{stack, Met, Ran, Ready};
use dsw_nt::symbols::{name_of, place_of, Symbols};
use dsx_memory::Pool;
use dsx_syscall::bare::{Fault, Standing};
use dsx_syscall::x86_64::{Reg, Value};

/// How many of the first faults are told with their stacks.
const WHOLE: usize = 2;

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

/// Where the code stands, in one line.
pub fn stands(ready: &Ready, symbols: &[u8], standing: &Standing) -> String {
    let at = standing.at;
    place(ready, symbols, at).unwrap_or_else(|| format!("{at:#x}"))
}

/// Says which places of the libraries are on a stack. Not every one is a caller: a word there may have been
/// left by code that returned.
fn callers(ready: &Ready, symbols: &[u8], stack: &[u64]) {
    for (index, word) in stack.iter().enumerate() {
        if let Some(said) = place(ready, symbols, *word) {
            println!("  stack+{:#x}: {said}", index * 8);
        }
    }
}

/// Says why the kernel gave up, if it did: it keeps the number of the reason and four more there.
fn gave_up(ready: &Ready, symbols: &[u8], read: &dyn Fn(u64) -> Option<u64>) {
    let Some(kernel) = ready.linked.libraries.first() else {
        return;
    };
    let Some(place) = place_of(symbols, &kernel.sections, "KiBugCheckData") else {
        return println!("the symbols do not say where the kernel keeps why it gave up");
    };
    let words = (0..5).map(|index| read(kernel.base + u64::from(place) + index * 8));
    match words.collect::<Option<Vec<_>>>().as_deref() {
        Some([0, ..]) => println!("the kernel did not give up"),
        Some([why, with @ ..]) => println!("the kernel gave up: {why:#x}, with {with:#x?}"),
        _ => println!("why the kernel gave up cannot be read"),
    }
}

/// Says what is known of how a run stands, and gives where it does.
pub fn told(
    ready: &Ready,
    symbols: &[u8],
    memory: &Pool,
    ran: &Ran,
    standing: &Standing,
) -> String {
    for (
        index,
        Met {
            fault: one,
            standing,
            stack,
        },
    ) in ran.faults.iter().enumerate()
    {
        println!("{}", fault(ready, symbols, one));
        if index < WHOLE {
            let [rcx, rdx, r8, r9] = standing.given;
            println!("  rcx {rcx:#x}, rdx {rdx:#x}, r8 {r8:#x}, r9 {r9:#x}");
            callers(ready, symbols, stack);
        }
    }
    let read = |at: u64| space::read(memory, standing.tables, at);
    gave_up(ready, symbols, &read);
    let asked = &ran.asked;
    println!("left the compartment so far: {:?}", ran.counts);
    println!(
        "asked for what is not there: ports {:x?}, registers read {:x?}, written {:x?}",
        asked.ports, asked.read, asked.written
    );
    match ran.controller {
        Some(own) => println!(
            "its interrupt controller: on {}, timer {:#x}, begun {:#x}, left {:#x}",
            own.on >> 8 & 1,
            own.timer,
            own.begun,
            own.left
        ),
        None => println!("this host does not tell of its interrupt controller"),
    }
    println!(
        "stands at {:#x}, stack {:#x}, flags {:#x}, rax {:#x}, tables {:#x}, last fault at {:#x}",
        standing.at,
        standing.stack,
        standing.flags,
        standing.result,
        standing.tables,
        standing.fault
    );
    callers(ready, symbols, &stack(memory, standing));
    if let Ok(known) = Symbols::read(symbols) {
        let block = ready.start.registers.iter().rev();
        let block = block.into_iter().find_map(|(reg, value)| match value {
            Value::Word(word) if *reg == Reg::Rcx => Some(*word),
            _ => None,
        });
        let names = empty(&known, &read, block.unwrap_or(0));
        println!(
            "addresses in what was handed that lead nowhere: {}",
            names.join(", ")
        );
    }
    stands(ready, symbols, standing)
}
