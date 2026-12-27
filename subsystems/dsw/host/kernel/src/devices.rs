//! The guest's devices and drivers as its kernel keeps them, for whoever looks for what a start waits for: which device has
//! which driver and how far it came, and what the kernel brought itself beside what the start had put there.

use dsw_nt::space;
use dsw_nt::start::Ready;
use dsw_nt::symbols::Symbols;
use dsx_memory::Pool;

use crate::programs::status;
use crate::stopped::function;
use crate::threads::listed;

/// The addresses of the kernel's.
const KERNEL: u64 = 0xFFFF_8000_0000_0000;
/// A tree that is not whole has no end.
const MOST: usize = 10_000;

/// The text whose length, room and place are at `at`. `None` for what is none.
pub fn text(memory: &Pool, tables: u64, at: u64) -> Option<String> {
    let word = |at: u64| space::read(memory, tables, at);
    let (lens, letters) = (word(at)?, word(at.checked_add(8)?)?);
    let [len, room] = [lens as u16, (lens >> 16) as u16];
    if len == 0 || len % 2 != 0 || room < len || letters < KERNEL {
        return None;
    }
    let mut bytes = vec![0; len.into()];
    space::read_all(memory, tables, letters, &mut bytes)?;
    let text = dsw_nt::bytes::wide(&bytes);
    let is_text = text.encode_utf16().count() * 2 == bytes.len()
        && !text.contains(|letter: char| letter.is_control() || letter == '\u{FFFD}');
    is_text.then_some(text)
}

pub fn tell(ready: &Ready, symbols: &[u8], memory: &Pool, tables: u64) {
    if let Err(why) = drivers(ready, symbols, memory, tables) {
        println!("the drivers: {why}");
    }
    if let Err(why) = devices(ready, symbols, memory, tables) {
        println!("the devices: {why}");
    }
}

fn drivers(ready: &Ready, symbols: &[u8], memory: &Pool, tables: u64) -> dsw_nt::Result<()> {
    let known = Symbols::read(symbols)?;
    let layout = known.layout("_KLDR_DATA_TABLE_ENTRY")?;
    let [links, base, name] = ["InLoadOrderLinks", "DllBase", "BaseDllName"];
    let [links, base, name] = [
        layout.field(links)?,
        layout.field(base)?,
        layout.field(name)?,
    ];
    let head = function(ready, symbols, "PsLoadedModuleList");
    let head = head.ok_or("the symbols do not say where their list is")?;
    let read = |at: u64| space::read(memory, tables, at);
    let mut own = ready
        .linked
        .libraries
        .iter()
        .map(|one| one.base)
        .collect::<Vec<_>>();
    let mut brought = Vec::new();
    for at in listed(&read, head) {
        let at = at.wrapping_sub(links as u64);
        let base = read(at + base as u64).unwrap_or(0);
        match own.iter().position(|one| *one == base) {
            Some(known) => {
                own.swap_remove(known);
            }
            None => {
                let name = text(memory, tables, at + name as u64);
                brought.push(format!(
                    "{} at {base:#x}",
                    name.unwrap_or_else(|| "?".to_owned())
                ));
            }
        }
    }
    println!(
        "the kernel brought {} drivers itself: {}",
        brought.len(),
        brought.join(", ")
    );
    let gone = ready
        .linked
        .libraries
        .iter()
        .filter(|one| own.contains(&one.base));
    let gone: Vec<_> = gone.map(|one| &*one.name).collect();
    println!(
        "and {} that the start had brought are gone: {}",
        gone.len(),
        gone.join(", ")
    );
    Ok(())
}

fn devices(ready: &Ready, symbols: &[u8], memory: &Pool, tables: u64) -> dsw_nt::Result<()> {
    let known = Symbols::read(symbols)?;
    let layout = known.layout("_DEVICE_NODE")?;
    let field = |name: &str| layout.field(name).map(|at| at as u64);
    let [sibling, child, path, service] =
        ["Sibling", "Child", "InstancePath", "ServiceName"].map(field);
    let [state, problem, why] = ["State", "Problem", "ProblemStatus"].map(field);
    let (sibling, child, path, service) = (sibling?, child?, path?, service?);
    let (state, problem, why) = (state?, problem?, why?);
    let states = known.numbers("_PNP_DEVNODE_STATE")?;
    let top = function(ready, symbols, "IopRootDeviceNode");
    let read = |at: u64| space::read(memory, tables, at);
    let number = |at: u64| {
        let word = read(at & !7).unwrap_or(0);
        (word >> (at % 8 * 8)) as u32
    };
    let top = top
        .and_then(read)
        .ok_or("the symbols do not say where the first one is")?;
    let mut waiting = vec![(top, 0)];
    let mut count = 0;
    println!("the devices, each below the one that it is on:");
    while let Some((at, depth)) = waiting.pop().filter(|_| count < MOST) {
        count += 1;
        let next = |of: u64| read(at + of).filter(|next| *next >= KERNEL);
        waiting.extend(
            next(sibling)
                .filter(|_| depth > 0)
                .map(|next| (next, depth)),
        );
        waiting.extend(next(child).map(|next| (next, depth + 1)));
        let text = |of: u64| text(memory, tables, at + of).unwrap_or_else(|| "?".to_owned());
        let now = number(at + state);
        let mut names = states.fields.iter().filter(|(_, one)| **one as u32 == now);
        let name = names
            .next()
            .map_or(format!("{now:#x}"), |(name, _)| name.clone());
        let mut said = format!("{} by {}: {name}", text(path), text(service));
        if number(at + problem) != 0 {
            said += &format!(
                ", problem {}, {}",
                number(at + problem),
                status(number(at + why))
            );
        }
        println!("{}{said}", "  ".repeat(depth + 1));
    }
    Ok(())
}
