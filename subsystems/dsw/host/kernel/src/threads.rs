//! Where every thread of the guest's kernel is, by the kernel's own lists of processes and threads and the structures that
//! its symbols tell of, for whoever looks for what a start waits for.

use dsw_nt::space;
use dsw_nt::start::Ready;
use dsw_nt::symbols::Symbols;
use dsx_memory::Pool;
use dsx_syscall::bare::Standing;

use crate::stopped::{called_from, function};

/// How long a list may be, and how many words of a stack are looked at. A list that is not whole has no end.
const MOST: usize = 10_000;
const WORDS: u64 = 1024;
/// How many callers are said of each thread.
const SAID: usize = 24;

/// Whether what a thread does and what it waits for, as the public headers number them.
const STATES: [&str; 10] = [
    "begun",
    "ready",
    "running",
    "standing by",
    "ended",
    "waiting",
    "between",
    "ready later",
    "for a gate",
    "for its process",
];
const REASONS: [&str; 16] = [
    "Executive",
    "FreePage",
    "PageIn",
    "PoolAllocation",
    "DelayExecution",
    "Suspended",
    "UserRequest",
    "WrExecutive",
    "WrFreePage",
    "WrPageIn",
    "WrPoolAllocation",
    "WrDelayExecution",
    "WrSuspended",
    "WrUserRequest",
    "WrEventPair",
    "WrQueue",
];

struct Fields {
    processes: usize,
    name: usize,
    threads: usize,
    next: usize,
    begins: usize,
    state: usize,
    reason: usize,
    stack: usize,
    base: usize,
    limit: usize,
}

fn fields(symbols: &Symbols) -> dsw_nt::Result<Fields> {
    let process = symbols.layout("_EPROCESS")?;
    let thread = symbols.layout("_ETHREAD")?;
    let own = symbols.layout("_KTHREAD")?;
    Ok(Fields {
        processes: process.field("ActiveProcessLinks")?,
        name: process.field("ImageFileName")?,
        threads: process.field("ThreadListHead")?,
        next: thread.field("ThreadListEntry")?,
        begins: thread.field("StartAddress")?,
        state: own.field("State")?,
        reason: own.field("WaitReason")?,
        stack: own.field("KernelStack")?,
        base: own.field("StackBase")?,
        limit: own.field("StackLimit")?,
    })
}

/// The parts of the list at `head`, each by where it is itself.
pub fn listed(read: &dyn Fn(u64) -> Option<u64>, head: u64) -> Vec<u64> {
    let next = std::iter::successors(read(head), |at| read(*at));
    next.take_while(|at| *at != head).take(MOST).collect()
}

/// What was asked for by name: how long it is, the folder that it is in, and where the name is.
const ASKED: u64 = 0x30;

/// Says of each thread that runs who called whom, as far as its stack still has it, and which names it asked the system for:
/// files, keys and all else that the system has by its name. The stack goes from what was last to what was first, and has
/// what calls that are over have left there, so not all of it is of what the thread does now.
pub fn running(ready: &Ready, symbols: &[u8], memory: &Pool, tables: u64) {
    const CALLS: usize = 80;
    let known = Symbols::read(symbols).and_then(|symbols| fields(&symbols));
    let head = function(ready, symbols, "PsActiveProcessHead");
    let (Ok(of), Some(head)) = (known, head) else {
        return;
    };
    let read = |at: u64| space::read(memory, tables, at);
    for process in listed(&read, head) {
        let process = process.wrapping_sub(of.processes as u64);
        for thread in listed(&read, process + of.threads as u64) {
            let thread = thread.wrapping_sub(of.next as u64);
            let word = |at: usize| read(thread + at as u64).unwrap_or(0);
            const RUNS: u8 = 2;
            let state = word(of.state & !7) >> (of.state % 8 * 8);
            let (limit, base) = (word(of.limit), word(of.base));
            if state as u8 != RUNS || base <= limit || base - limit > 1 << 20 {
                continue;
            }
            println!("the stack of the thread {thread:#x}, which runs:");
            let mut calls = 0;
            let mut names: Vec<String> = Vec::new();
            for at in (limit..base).step_by(8) {
                let Some(one) = read(at) else {
                    continue;
                };
                if one as u32 as u64 == ASKED {
                    let asked = asked(memory, tables, at);
                    names.extend(asked.filter(|name| !names.contains(name)));
                }
                let called = called_from(ready, symbols, &read, one, true);
                if let Some(called) = called.filter(|_| calls < CALLS) {
                    calls += 1;
                    println!("  {:#x} {called}", at - limit);
                }
            }
            println!("the names on it, the latest first:");
            for name in names {
                println!("  {name}");
            }
        }
    }
}

/// The name that is asked for at `at`, if something is.
fn asked(memory: &Pool, tables: u64, at: u64) -> Option<String> {
    /// The addresses of the kernel's.
    const KERNEL: u64 = 0xFFFF_8000_0000_0000;
    let word = |at: u64| space::read(memory, tables, at);
    let name = word(at + 16).filter(|at| *at >= KERNEL && at % 8 == 0)?;
    // Two lengths in bytes, and where the letters are.
    let (lens, letters) = (word(name)?, word(name + 8)?);
    let [len, room] = [lens as u16, (lens >> 16) as u16];
    if len == 0 || len % 2 != 0 || room < len || letters < KERNEL {
        return None;
    }
    let mut bytes = vec![0; len.into()];
    space::read_all(memory, tables, letters, &mut bytes)?;
    let text = dsw_nt::bytes::wide(&bytes);
    let is_text = !text.contains(|letter: char| letter.is_control() || letter == '\u{FFFD}');
    let folder = word(at + 8).filter(|folder| *folder != 0);
    let folder = folder.map_or(String::new(), |folder| format!(" in {folder:#x}"));
    is_text.then(|| format!("{text}{folder}"))
}

/// Says it of all of them.
pub fn tell(ready: &Ready, symbols: &[u8], memory: &Pool, standing: &Standing) {
    let known = Symbols::read(symbols).and_then(|symbols| fields(&symbols));
    let of = match known {
        Ok(of) => of,
        Err(why) => return println!("the threads: {why}"),
    };
    let read = |at: u64| space::read(memory, standing.tables, at);
    let byte = |at: u64| read(at & !7).map(|word| (word >> (at % 8 * 8)) as u8);
    let Some(processes) = function(ready, symbols, "PsActiveProcessHead") else {
        return println!("the symbols do not say where the list of processes is");
    };
    for process in listed(&read, processes) {
        let process = process - of.processes as u64;
        let name = (0..15).map_while(|at| byte(process + (of.name + at) as u64));
        let name: Vec<u8> = name.take_while(|byte| *byte != 0).collect();
        println!("process {process:#x} {}", String::from_utf8_lossy(&name));
        for thread in listed(&read, process + of.threads as u64) {
            let thread = thread - of.next as u64;
            let word = |at: usize| read(thread + at as u64).unwrap_or(0);
            let small = |at: usize| usize::from(byte(thread + at as u64).unwrap_or(u8::MAX));
            let (state, reason) = (small(of.state), small(of.reason));
            let said = STATES.get(state).copied().unwrap_or("?");
            let begins = called_from(ready, symbols, &read, word(of.begins), false);
            print!("  thread {thread:#x} is {said}");
            // The field has the last reason, also when it no longer waits.
            const WAITS: usize = 5;
            if state == WAITS {
                let named = REASONS.get(reason).map(|name| (*name).to_owned());
                print!(" ({})", named.unwrap_or_else(|| reason.to_string()));
            }
            println!(", begun at {}", begins.unwrap_or_else(|| "?".to_owned()));
            if state != WAITS {
                continue;
            }
            let (top, base) = (word(of.stack), word(of.base));
            let words = base.saturating_sub(top) / 8;
            let callers = (0..words.min(WORDS)).filter_map(|index| {
                let word = read(top + index * 8)?;
                called_from(ready, symbols, &read, word, true)
            });
            for caller in callers.take(SAID) {
                println!("    {caller}");
            }
        }
    }
}
