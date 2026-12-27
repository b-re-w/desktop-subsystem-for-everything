//! `dsw-kernel`: DSW's kernel process. It holds the guest's memory, puts the kernel of an installed system
//! into it, and runs that kernel's own threads in a compartment of its own.
//!
//! ```text
//! dsw-kernel --symbols <file> [--memory <MiB>] [--options <words>]
//!                          starts the guest's system
//! dsw-kernel --call <library> <function> [<number>]...
//!                          calls one function that a library of it gives, and says what it returns
//! dsw-kernel --about       says which file of symbols belongs to its kernel
//! ```
//!
//! The system is this computer's own where that is a release that DSW starts. `--system <folder>` before the
//! rest names another one: the folder that has its System32, or an image of it (`.iso`).
//!
//! The files are read and never written, and nothing of them is said but names and numbers: what went
//! wrong and where the processor stood. It ends with 0 when a function returned, with 2 when its words
//! were wrong, and with 1 otherwise: a system that runs does not end by itself so far.

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
mod stopped;

use std::path::PathBuf;
use std::process::ExitCode;

use dsw_nt::linked::Files;
use dsw_nt::pe::Image;
use dsw_nt::start::{function, prepare, Ready, KERNEL_FILE};
use dsw_system::folder::Installed;
use dsx_memory::Pool;

/// How much memory the guest is told it has, in MiB. The host gives what is used of it alone.
const MEMORY: u64 = 2048;

const USAGE: &str = "usage: dsw-kernel [--system <folder>] --symbols <file> [--memory <MiB>] \
    [--options <words>] | dsw-kernel [--system <folder>] --call <library> <function> [<number>]... | \
    dsw-kernel [--system <folder>] --about";

/// What the words ask for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Asked {
    system: Option<PathBuf>,
    symbols: Option<PathBuf>,
    memory: Option<u64>,
    options: String,
    call: Option<(String, String, Vec<u64>)>,
    about: bool,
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
            "--system" => asked.system = Some(words.next()?.into()),
            "--about" => asked.about = true,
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
    let wants = [asked.call.is_some(), asked.symbols.is_some(), asked.about];
    (wants.iter().filter(|one| **one).count() == 1).then_some(asked)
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

/// Says what the kernel's maker knows its file of symbols by. The file itself is the user's to get.
fn about(files: &dyn Files) -> Result<(), String> {
    let kernel = files.file(KERNEL_FILE);
    let kernel = kernel.ok_or_else(|| format!("the installed system has no {KERNEL_FILE}"))?;
    let image = Image::read(&kernel)?;
    let symbols = image.symbols(&image.laid_out());
    let symbols = symbols.ok_or("the kernel names no file of symbols")?;
    println!("{} {}", symbols.name, symbols.key());
    Ok(())
}

fn start(asked: &Asked) -> Result<(), String> {
    let (files, said): (Box<dyn Files>, _) = match &asked.system {
        Some(folder) => (
            Box::new(Installed(folder.clone())),
            folder.display().to_string(),
        ),
        None => dsw_system::files()?,
    };
    println!("the guest's system: {said}");
    if asked.about {
        return about(&*files);
    }
    let len = asked.memory.unwrap_or(MEMORY).checked_mul(1 << 20);
    let len = len.ok_or("that is more memory than there is")?;
    let memory = Pool::create(len).map_err(|why| format!("the guest's memory: {why}"))?;
    let ready = match (&asked.call, &asked.symbols) {
        (Some((library, name, numbers)), _) => function(&memory, &*files, library, name, numbers)?,
        (None, Some(symbols)) => {
            let read = std::fs::read(symbols);
            let read = read.map_err(|why| format!("reading {}: {why}", symbols.display()))?;
            prepare(&memory, &*files, &read, &asked.options)?
        }
        (None, None) => return Err(USAGE.to_owned()),
    };
    for library in &ready.linked.libraries {
        println!("{:#x} {:#x} {}", library.base, library.len, library.name);
    }
    for absent in &ready.linked.absent {
        println!("nothing stands for {absent}");
    }
    let symbols = match &asked.symbols {
        Some(symbols) => std::fs::read(symbols).unwrap_or_default(),
        None => Vec::new(),
    };
    run(&memory, &ready, &symbols)
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn run(memory: &Pool, ready: &Ready, symbols: &[u8]) -> Result<(), String> {
    use dsw_nt::start::{run, Ended};

    // Only whoever has the symbols looks into a fault.
    let ran = run(memory, &ready.start, !symbols.is_empty())?;
    let (ended, asked) = (ran.ended, ran.asked);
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
            let place = stopped::told(ready, symbols, memory, &standing, &ran.faults);
            let fault = standing.fault;
            Err(format!(
                "the kernel stopped at {place}: {why} (last fault at {fault:#x})"
            ))
        }
    }
}

#[cfg(not(all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
fn run(_: &Pool, _: &Ready, _: &[u8]) -> Result<(), String> {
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
        // Without a folder it is this computer's own system, or an image.
        let asked = read(&words("--symbols k.pdb")).unwrap();
        assert_eq!((asked.system, asked.about), (None, false));
        assert!(read(&words("--about")).unwrap().about);
        for wrong in [
            "--system s",
            "--about --symbols k.pdb",
            "--system s --symbols k.pdb --call a F",
            "--system s --call a",
            "--system s --call a F x",
            "--other",
        ] {
            assert_eq!(read(&words(wrong)), None, "{wrong}");
        }
    }
}
