//! Where the kernel stopped, by the names its maker gives its places, for whoever looks into it.

use dsw_nt::handed::empty;
use dsw_nt::space;
use dsw_nt::start::Ready;
use dsw_nt::symbols::{name_of, Symbols};
use dsx_memory::Pool;
use dsx_syscall::bare::Standing;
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

/// Says what is known of a processor that stands, and gives where it does.
pub fn told(ready: &Ready, symbols: &[u8], memory: &Pool, standing: &Standing) -> String {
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
