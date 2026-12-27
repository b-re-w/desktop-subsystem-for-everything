//! Where the kernel stopped, by the names its maker gives its places, for whoever looks into it.

use std::collections::BTreeMap;

use dsw_nt::handed::empty;
use dsw_nt::space::{self, KERNEL};
use dsw_nt::start::{stack, Met, Ran, Ready, Touch};
use dsw_nt::symbols::{name_of, place_of, Layout, Symbols};
use dsx_memory::Pool;
use dsx_syscall::bare::{Fault, Standing};
use dsx_syscall::x86_64::{Reg, Value};

use crate::devices::text;
use crate::number;
use crate::programs::{self, status, Program};
use crate::reasons::{advice, name};
use crate::threads;

const PAGE_FAULT: u8 = 14;
/// Why the kernel gives up when a program or a part of the system ends that it cannot be without.
const PROGRAM_ENDED: u64 = 0xC000_021A;
/// How many faults are told with their stacks beside the first one: of those that only a mistake makes.
const WHOLE: usize = 4;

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

/// The place `at` in a library, and with `is_behind_call` only one that a call instruction is right before: what a stack has
/// of the function that called.
pub fn called_from(
    ready: &Ready,
    symbols: &[u8],
    read: &dyn Fn(u64) -> Option<u64>,
    at: u64,
    is_behind_call: bool,
) -> Option<String> {
    let said = place(ready, symbols, at)?;
    if !is_behind_call {
        return Some(said);
    }
    let byte = |back: u64| {
        let at = at.checked_sub(back)?;
        read(at & !7).map(|word| (word >> (at % 8 * 8)) as u8)
    };
    // One with a distance, and those by an address in memory or in a register.
    const NEAR: u8 = 0xE8;
    const OTHER: u8 = 0xFF;
    let is_call = |more: u8| more >> 3 & 7 == 2;
    let others = [(2, 1), (3, 2), (6, 5), (7, 6)].into_iter();
    let mut others = others.map(|(first, more)| Some((byte(first)?, byte(more)?)));
    let is_other =
        others.any(|two| two.is_some_and(|(first, more)| first == OTHER && is_call(more)));
    (byte(5) == Some(NEAR) || is_other).then_some(said)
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

/// A fault in words, made by whoever had the tables at `tables`.
fn fault(
    ready: &Ready,
    symbols: &[u8],
    programs: &[Program],
    tables: u64,
    fault: &Fault,
) -> String {
    let region = |at: u64| {
        let known = programs::place(programs, tables, at);
        known.unwrap_or_else(|| region(ready, symbols, at))
    };
    let from = region(fault.at);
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
        let what = region(fault.address);
        said += &format!(": it {did} {:#x}, {why}: {what}", fault.address);
    }
    said
}

/// Where the code stands, in one line.
pub fn stands(ready: &Ready, symbols: &[u8], standing: &Standing) -> String {
    let at = standing.at;
    place(ready, symbols, at).unwrap_or_else(|| format!("{at:#x}"))
}

/// A word, and what is there when it is an address of the kernel's.
fn word_told(ready: &Ready, symbols: &[u8], word: u64) -> String {
    if word < KERNEL {
        return format!("{word:#x}");
    }
    format!("{word:#x}, {}", region(ready, symbols, word))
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
fn gave_up(ready: &Ready, symbols: &[u8], read: &dyn Fn(u64) -> Option<u64>, there: (&Pool, u64)) {
    let Some(kernel) = ready.linked.libraries.first() else {
        return;
    };
    let Some(place) = place_of(symbols, &kernel.sections, "KiBugCheckData") else {
        return println!("the symbols do not say where the kernel keeps why it gave up");
    };
    let words = (0..5).map(|index| read(kernel.base + u64::from(place) + index * 8));
    match words.collect::<Option<Vec<_>>>().as_deref() {
        Some([0, ..]) => println!("the kernel did not give up"),
        Some([why, with @ ..]) => {
            let word = |index: usize| with.get(index).copied().unwrap_or(0);
            let advice = advice(*why, [word(0), word(1)]);
            let name = name(*why, word(0)).unwrap_or_else(|| "no name is known".to_owned());
            let with: Vec<_> = (with.iter())
                .map(|word| word_told(ready, symbols, *word))
                .collect();
            println!("the kernel gave up: {why:#x} ({name}), with");
            for word in with {
                println!("  {word}");
            }
            if *why == PROGRAM_ENDED {
                // What it was that ended, in the kernel's own words, as letters or as a text with its length.
                let (memory, tables) = there;
                let mut letters = [0; 128];
                let found = space::read_all(memory, tables, word(0), &mut letters);
                let letters = letters.split(|byte| *byte == 0).next().unwrap_or_default();
                let text = text(memory, tables, word(0))
                    .or(found.map(|()| String::from_utf8_lossy(letters).into_owned()));
                println!(
                    "that is: {}, which ended with {}",
                    text.unwrap_or_else(|| "nothing that can be read".to_owned()),
                    status(word(1) as u32)
                );
            }
            if let Some(advice) = advice {
                println!("{advice}");
            }
        }
        _ => println!("why the kernel gave up cannot be read"),
    }
}

/// Whether the kernel ended because something in it went wrong. Where nobody can tell, it is taken to be so.
pub fn is_wrong_end(ready: &Ready, symbols: &[u8], memory: &Pool, standing: &Standing) -> bool {
    let kernel = ready.linked.libraries.first();
    let why = kernel.and_then(|kernel| {
        let place = place_of(symbols, &kernel.sections, "KiBugCheckData")?;
        space::read(memory, standing.tables, kernel.base + u64::from(place))
    });
    why != Some(0)
}

/// Where the kernel's function `name` is.
pub fn function(ready: &Ready, symbols: &[u8], name: &str) -> Option<u64> {
    let kernel = ready.linked.libraries.first()?;
    let inside = place_of(symbols, &kernel.sections, name)?;
    Some(kernel.base + u64::from(inside))
}

/// The address that `place` is: a name of the symbols', a number, `gates` for where the processor's gates are
/// `processor` for what the kernel keeps of it or `handed` for
/// what the loader hands it, with `+` and a number behind it for what is further on.
/// With `*` before it, it is where that place leads.
pub fn address(
    ready: &Ready,
    symbols: &[u8],
    read: &dyn Fn(u64) -> Option<u64>,
    place: &str,
) -> Option<u64> {
    if let Some(place) = place.strip_prefix('*') {
        return read(address(ready, symbols, read, place)?);
    }
    if let Some((place, more)) = place.split_once('+') {
        return address(ready, symbols, read, place)?.checked_add(number(more)?);
    }
    let register = |wanted| {
        let mut all = ready.start.registers.iter().rev();
        all.find_map(|(reg, value)| match value {
            Value::Word(word) if *reg == wanted => Some(*word),
            _ => None,
        })
    };
    match place {
        "gates" => Some(ready.start.gates.base),
        "processor" => register(Reg::GsBase),
        "handed" => register(Reg::Rcx),
        _ => number(place).or_else(|| function(ready, symbols, place)),
    }
}

/// Says what the kernel is about to touch at `address`.
pub fn touched(ready: &Ready, symbols: &[u8], touch: &Touch, address: u64) {
    let from = word_told(ready, symbols, touch.from);
    let did = if touch.write { "writes" } else { "reads" };
    println!(
        "{from} {did} {}, which had {:#x} in its word",
        word_told(ready, symbols, address),
        touch.had
    );
}

/// The first of the tables that the processor begins with.
pub fn tables(ready: &Ready) -> Option<u64> {
    ready
        .start
        .registers
        .iter()
        .find_map(|(reg, value)| match value {
            Value::Word(word) if *reg == Reg::Cr3 => Some(*word),
            _ => None,
        })
}

/// The fields of the structure `name`, or with `#` and a length for it, such as `#0x80`, those of one that nobody
/// tells of: each of its words by its place.
pub fn layout(symbols: &[u8], name: &str) -> Result<Layout, String> {
    /// Longer than any that this is for.
    const MOST: u64 = 0x1000;
    let Some(len) = name.strip_prefix('#') else {
        return Symbols::read(symbols)?.layout(name);
    };
    let len = number(len).filter(|len| *len <= MOST);
    let len = len.ok_or_else(|| format!("{name} is no length of a structure"))? as usize;
    Ok(Layout {
        name: name.to_owned(),
        len,
        fields: (0..len / 8)
            .map(|index| (format!("word{index}"), index * 8))
            .collect(),
    })
}

/// Puts one more part into the empty list that `asked` names, as `place:_STRUCTURE.Field`, before the kernel
/// starts. The part has nothing in it but the list: what the kernel reads of it says what it is to be. It is behind
/// what the loader hands the kernel, at `handed+0x800`.
pub fn add(ready: &Ready, symbols: &[u8], memory: &Pool, asked: &str) {
    const BEHIND: &str = "handed+0x800";
    let put = || {
        let tables = tables(ready)?;
        let read = |at: u64| space::read(memory, tables, at);
        let (place, field) = asked.split_once(':')?;
        let (name, field) = field.split_once('.')?;
        let field = layout(symbols, name).ok()?.field(field).ok()?;
        let head = address(ready, symbols, &read, place)?.checked_add(field as u64)?;
        let part = address(ready, symbols, &read, BEHIND)?;
        if read(head)? != head || read(part)? != 0 {
            return None;
        }
        for (at, to) in [(head, part), (part, head)] {
            let both = [to, to].map(u64::to_le_bytes).concat();
            space::write(memory, tables, at, &both)?;
        }
        Some(part)
    };
    match put() {
        Some(part) => println!("{asked} has a part at {part:#x} ({BEHIND})"),
        None => println!("{asked}: there is no such list, or it is not empty"),
    }
}

/// The words that were put into memory before the kernel starts.
#[derive(Default)]
pub struct Words {
    at: Vec<u64>,
    texts: u64,
}

/// Puts a word into memory before the kernel starts, for `asked` as `place=value`. The value is a number or what
/// [`address`] takes, or with `text:` before it a text, which is put behind what the loader hands the kernel: the
/// word is its address then.
pub fn word(ready: &Ready, symbols: &[u8], memory: &Pool, asked: &str, words: &mut Words) {
    /// Where the texts are, and how much room each has.
    const TEXTS: &str = "handed+0x900";
    const ROOM: usize = 0x80;
    /// How many there is room for in the page.
    const MOST: u64 = 14;
    let mut put = || {
        let tables = tables(ready)?;
        let read = |at: u64| space::read(memory, tables, at);
        let (place, value) = asked.split_once('=')?;
        let at = address(ready, symbols, &read, place)?;
        let value = match value.strip_prefix("text:") {
            Some(text) => {
                let text = wide(text);
                if text.len() > ROOM || words.texts == MOST {
                    return None;
                }
                let room = address(ready, symbols, &read, TEXTS)? + words.texts * ROOM as u64;
                words.texts += 1;
                space::write(memory, tables, room, &text)?;
                room
            }
            None => address(ready, symbols, &read, value)?,
        };
        space::write(memory, tables, at, &value.to_le_bytes())?;
        words.at.push(at);
        Some((at, value))
    };
    match put() {
        Some((at, value)) => println!("{asked}: {value:#x} is at {at:#x}"),
        None => println!("{asked}: there is no such place, or the text is too long"),
    }
}

/// `text` as the kernel has texts, with a zero at its end.
fn wide(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// What a mark is: 32 bits that no address has, and the number of the mark.
const MARK: u64 = 0xAAAA_0000;

/// Puts a mark of its own into every word that is zero of the structure that `asked` names, as [`show`] takes
/// it, before the kernel starts, and says which is whose: a mark that turns up later says which field was
/// read. `next` counts them, and what is in `words` stays. Behind a `-` are the fields that are left alone, with commas between them.
pub fn mark(
    ready: &Ready,
    symbols: &[u8],
    memory: &Pool,
    asked: &str,
    words: &Words,
    next: &mut u64,
) {
    let Some(tables) = tables(ready) else {
        return;
    };
    let read = |at: u64| space::read(memory, tables, at);
    let (whole, without) = asked.split_once('-').unwrap_or((asked, ""));
    let without: Vec<&str> = without.split(',').collect();
    let found = whole.split_once(':').and_then(|(place, name)| {
        let at = address(ready, symbols, &read, place)?;
        Some((at, layout(symbols, name).ok()?))
    });
    let Some((at, layout)) = found else {
        return println!("{asked}: there is no such place or structure to mark");
    };
    let mut places: BTreeMap<usize, &str> = BTreeMap::new();
    for (name, place) in &layout.fields {
        places.entry(*place).or_insert(name);
    }
    let ends = places.keys().copied().skip(1).chain([layout.len]);
    for ((place, name), end) in places.iter().zip(ends) {
        let into = at + *place as u64;
        if end - place != 8
            || read(into) != Some(0)
            || without.contains(name)
            || words.at.contains(&into)
        {
            continue;
        }
        *next += 1;
        let word = MARK + *next;
        if space::write(memory, tables, into, &word.to_le_bytes()).is_some() {
            println!("mark {word:#x}: {asked} +{place:#x} {name}");
        }
    }
}

/// Says what is in the kernel's memory now, for `asked` as `place:_STRUCTURE`: every field that is not zero, by
/// its first word. With `[8]` behind the structure it is 8 of them,
/// one behind another. Without a structure it is the word at the place. The place is what [`address`] takes.
pub fn show(ready: &Ready, symbols: &[u8], memory: &Pool, standing: &Standing, asked: &str) {
    let read = |at: u64| space::read(memory, standing.tables, at);
    let (place, name) = match asked.split_once(':') {
        Some((place, name)) => (place, Some(name)),
        None => (asked, None),
    };
    let Some(at) = address(ready, symbols, &read, place) else {
        return println!("{asked}: there is no such place");
    };
    if let Some((name, count)) = name.and_then(|name| name.strip_suffix(']')?.split_once('[')) {
        let len = layout(symbols, name).map(|layout| layout.len as u64);
        let (Ok(len), Some(count)) = (len, number(count)) else {
            return println!("{asked}: there is no such structure, or no such number of them");
        };
        for index in 0..count {
            let one = format!("{:#x}:{name}", at + index * len);
            show(ready, symbols, memory, standing, &one);
        }
        return;
    }
    let Some(name) = name else {
        let word = read(at).map(|word| word_told(ready, symbols, word));
        let word = word.unwrap_or_else(|| "no page is there".to_owned());
        return println!("{asked} at {at:#x}: {word}");
    };
    let layout = match layout(symbols, name) {
        Ok(layout) => layout,
        Err(why) => return println!("{asked}: {why}"),
    };
    println!("{asked} at {at:#x}:");
    // Several fields are at one place where parts of it have names of their own.
    let mut places: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for (name, place) in &layout.fields {
        places.entry(*place).or_default().push(name);
    }
    let ends = places.keys().copied().skip(1).chain([layout.len]);
    for ((place, names), end) in places.iter().zip(ends) {
        let Some(word) = read(at + *place as u64) else {
            println!("  +{place:#x} {}: no page is there", names[0]);
            continue;
        };
        let word = match end - place {
            len @ 0..8 => word & ((1 << (len * 8)) - 1),
            _ => word,
        };
        if word != 0 {
            let more = match names.len() {
                1 => String::new(),
                all => format!(" and {} more", all - 1),
            };
            let told = word_told(ready, symbols, word);
            println!("  +{place:#x} {}{more}: {told}", names[0]);
        }
    }
}

/// Whether nothing but a mistake makes such a fault. Page faults are ordinary, but for the lowest addresses:
/// nothing is ever there, and code comes there by a pointer that was not filled in.
fn is_wrong(fault: &Fault) -> bool {
    const LOWEST: u64 = 0x1_0000;
    fault.vector != PAGE_FAULT || fault.address < LOWEST
}

/// Says what is known of how a run stands, and gives where it does.
pub fn told(
    ready: &Ready,
    symbols: &[u8],
    memory: &Pool,
    ran: &Ran,
    standing: &Standing,
) -> String {
    // Those that there were at the end: the file of a fault is found where its program is still there.
    let programs = programs::all(ready, symbols, memory, standing.tables);
    let programs = programs.unwrap_or_else(|why| {
        println!("the programs: {why}");
        Vec::new()
    });
    let mut whole = 0;
    for (
        index,
        Met {
            fault: one,
            standing,
            stack,
        },
    ) in ran.faults.iter().enumerate()
    {
        let tables = standing.tables;
        println!("{}", fault(ready, symbols, &programs, tables, one));
        if index == 0 || (whole < WHOLE && is_wrong(one)) {
            whole += 1;
            let [rcx, rdx, r8, r9] = standing.given;
            println!(
                "  rcx {rcx:#x}, rdx {rdx:#x}, r8 {r8:#x}, r9 {r9:#x}, rax {:#x}",
                standing.result
            );
            let names = ["rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15"];
            for (name, word) in names.iter().zip(standing.kept) {
                println!("  {name} {}", word_told(ready, symbols, word));
            }
            // All of it: what the callers kept there says what they were given.
            println!(
                "  its stack is at {}",
                word_told(ready, symbols, standing.stack)
            );
            for (index, word) in stack.iter().enumerate() {
                let known = programs::place(&programs, tables, *word);
                let known = known.filter(|known| known.contains('+'));
                let told = known.unwrap_or_else(|| word_told(ready, symbols, *word));
                println!("  stack+{:#x}: {told}", index * 8);
            }
        }
    }
    let read = |at: u64| space::read(memory, standing.tables, at);
    gave_up(ready, symbols, &read, (memory, standing.tables));
    programs::tell(&programs);
    threads::running(ready, symbols, memory, standing.tables);
    let asked = &ran.asked;
    println!("left the compartment so far: {:?}", ran.counts);
    if ran.interrupted > 0 {
        println!(
            "the stretch that is looked at was interrupted {} times",
            ran.interrupted
        );
    }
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
        "stands at {:#x}, stack {:#x}, flags {:#x}, rax {:#x}, tables {:#x}, modes {:#x}, last fault at {:#x}",
        standing.at,
        standing.stack,
        standing.flags,
        standing.result,
        standing.tables,
        standing.modes,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr1_a_structure_that_nobody_tells_of_is_told_by_its_words() {
        let layout = layout(&[], "#0x18").unwrap();
        assert_eq!((layout.len, layout.fields.len()), (24, 3));
        assert_eq!(layout.field("word2"), Ok(16));
        assert!(super::layout(&[], "#x").is_err() && super::layout(&[], "_A").is_err());
    }

    #[test]
    fn w_fr1_a_fault_at_a_pointer_that_was_not_filled_in_is_told_whole() {
        let fault = |vector: u8, address: u64| Fault {
            vector,
            code: 0x10,
            address,
            at: 0,
        };
        assert!(is_wrong(&fault(PAGE_FAULT, 0)) && is_wrong(&fault(13, 0)));
        assert!(!is_wrong(&fault(PAGE_FAULT, 0xFFFF_C182_CD00_0000)));
    }
}
