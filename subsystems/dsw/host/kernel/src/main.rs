//! `dsw-kernel`: DSW's kernel process. It holds the guest's memory, puts the kernel of an installed system
//! into it, and runs that kernel's own threads in a compartment of its own.
//!
//! ```text
//! dsw-kernel --system <folder> --symbols <file> [--memory <MiB>] [--options <words>]
//!                          starts the system whose folder of the system (the one with System32) that is
//! dsw-kernel --system <folder> --call <library> <function> [<number>]...
//!                          calls one function that a library of it gives, and says what it returns
//! ```
//!
//! The files are read and never written, and nothing of them is said but names and numbers: what went
//! wrong and where the processor stood. It ends with 0 when a function returned, with 2 when its words
//! were wrong, and with 1 otherwise: a system that runs does not end by itself so far.

mod files;

use std::path::PathBuf;
use std::process::ExitCode;

use dsw_nt::start::{function, prepare, Ready};
use dsx_memory::Pool;

/// How much memory the guest is told it has, in MiB. The host gives what is used of it alone.
const MEMORY: u64 = 2048;

const USAGE: &str = "usage: dsw-kernel --system <folder> --symbols <file> [--memory <MiB>] \
    [--options <words>] | dsw-kernel --system <folder> --call <library> <function> [<number>]...";

/// What the words ask for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Asked {
    system: PathBuf,
    symbols: Option<PathBuf>,
    memory: Option<u64>,
    options: String,
    call: Option<(String, String, Vec<u64>)>,
}

/// A number as it is typed, `0x` before one of base 16.
fn number(word: &str) -> Option<u64> {
    match word.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => word.parse().ok(),
    }
}

fn read(words: &[String]) -> Option<Asked> {
    let mut asked = Asked::default();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--system" => asked.system = words.next()?.into(),
            "--symbols" => asked.symbols = Some(words.next()?.into()),
            "--memory" => asked.memory = Some(number(words.next()?)?),
            "--options" => asked.options = words.next()?.clone(),
            "--call" => {
                let (library, name) = (words.next()?.clone(), words.next()?.clone());
                let numbers = words.by_ref().map(|word| number(word));
                asked.call = Some((library, name, numbers.collect::<Option<_>>()?));
            }
            _ => return None,
        }
    }
    let is_whole = asked.call.is_some() != asked.symbols.is_some();
    (is_whole && !asked.system.as_os_str().is_empty()).then_some(asked)
}

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let Some(asked) = read(&words) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match start(&asked) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("dsw-kernel: {why}");
            ExitCode::FAILURE
        }
    }
}

fn start(asked: &Asked) -> Result<(), String> {
    let len = asked.memory.unwrap_or(MEMORY).checked_mul(1 << 20);
    let len = len.ok_or("that is more memory than there is")?;
    let memory = Pool::create(len).map_err(|why| format!("the guest's memory: {why}"))?;
    let files = files::Installed(asked.system.clone());
    let ready = match (&asked.call, &asked.symbols) {
        (Some((library, name, numbers)), _) => function(&memory, &files, library, name, numbers)?,
        (None, Some(symbols)) => {
            let read = std::fs::read(symbols);
            let read = read.map_err(|why| format!("reading {}: {why}", symbols.display()))?;
            prepare(&memory, &files, &read, &asked.options)?
        }
        (None, None) => return Err(USAGE.to_owned()),
    };
    for library in &ready.linked.libraries {
        println!("{:#x} {:#x} {}", library.base, library.len, library.name);
    }
    for absent in &ready.linked.absent {
        println!("nothing stands for {absent}");
    }
    run(&memory, &ready)
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn run(memory: &Pool, ready: &Ready) -> Result<(), String> {
    use dsw_nt::start::{run, Ended};

    let (ended, asked) = run(memory, &ready.start)?;
    if !asked.read.is_empty() || !asked.written.is_empty() {
        let (read, written) = (&asked.read, &asked.written);
        println!("registers that no processor here has: read {read:x?}, written {written:x?}");
    }
    match ended {
        Ended::Returned(result) => {
            println!("returned {result:#x}");
            Ok(())
        }
        Ended::Stopped(why, standing) => {
            let libraries = ready.linked.libraries.iter();
            let place = libraries
                .filter_map(|one| Some((one, standing.at.checked_sub(one.base)?)))
                .find(|(one, inside)| *inside < one.len.into());
            let place = place.map_or_else(
                || format!("{:#x}", standing.at),
                |(one, inside)| format!("{}+{inside:#x}", one.name),
            );
            let fault = standing.fault;
            Err(format!(
                "the kernel stopped at {place}: {why} (last fault at {fault:#x})"
            ))
        }
    }
}

#[cfg(not(all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
fn run(_: &Pool, _: &Ready) -> Result<(), String> {
    Err("this computer has no compartment for a kernel of this kind yet".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr1_the_kernels_program_takes_a_system_to_start_or_a_function_to_call() {
        let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
        let asked = read(&words("--system s --symbols k.pdb --memory 512")).unwrap();
        assert_eq!((asked.memory, asked.call), (Some(512), None));
        let asked = read(&words("--system s --call a.dll F 0x10 3")).unwrap();
        let call = ("a.dll".to_owned(), "F".to_owned(), vec![16, 3]);
        assert_eq!(asked.call, Some(call));
        for wrong in [
            "--system s",
            "--symbols k.pdb",
            "--system s --symbols k.pdb --call a F",
            "--system s --call a",
            "--system s --call a F x",
            "--other",
        ] {
            assert_eq!(read(&words(wrong)), None, "{wrong}");
        }
    }
}
