//! The guest that runs. The first program that is opened starts it, and it goes on after the last one, so that the next
//! program does not wait for a start.

use std::fs::File;
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::os::windows::io::AsHandle;

use dsw_link::account;
use dsw_link::programs::{Ended, Guest};
use dsx_base::background_process::{command_line, pipe, start, Console, Start};

/// What the kernel's process says goes here, in DSW's folder.
const LOG: &str = "guest.log";

/// The name of the account that the apps run in. The user is asked for it the first time, as nobody else can say it.
fn account_name() -> Result<String, String> {
    if let Some(name) = account::chosen()? {
        return Ok(name);
    }
    if !std::io::stdin().is_terminal() {
        return Err(
            "the account that the guest's apps run in has no name yet: `dsw account <name>` gives it one"
                .to_owned(),
        );
    }
    print!("The guest's apps run in an account of their own there. What is it to be called? ");
    let _ = std::io::stdout().flush();
    let mut name = String::new();
    std::io::stdin()
        .read_line(&mut name)
        .map_err(|why| why.to_string())?;
    account::choose(name.trim())?;
    Ok(name.trim().to_owned())
}

/// Names more words for the kernel's process, each in a line of its own, for whoever measures a start or looks into one.
const MORE: &str = "DSW_KERNEL_WORDS";

fn more_words() -> Vec<String> {
    let words = std::env::var(MORE).unwrap_or_default();
    let words = words.lines().filter(|word| !word.is_empty());
    words.map(str::to_owned).collect()
}

/// Starts the kernel's process, and returns when it waits for programs.
fn start_guest() -> Result<(), String> {
    let name = account_name()?;
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    let program = own.with_file_name("dsw-kernel.exe");
    let folder = dsw_system::kept::folder()?;
    let log = folder.join(LOG);
    let failed = |why| format!("writing {}: {why}", log.display());
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let says = File::create(&log).map_err(failed)?;
    let (told, tells) = pipe().map_err(|why| why.to_string())?;
    let words = ["--serve", "--account", &name].map(str::to_owned);
    let words: Vec<String> = words.into_iter().chain(more_words()).collect();
    let begins = Start {
        program: &program,
        line: &command_line(&program.to_string_lossy(), &words),
        folder: None,
        env: &[],
        // It says here that it waits. A program that is not told anything has no other use for what it reads.
        streams: [
            Some(tells.as_handle()),
            Some(says.as_handle()),
            Some(says.as_handle()),
        ],
        console: Console::Unseen,
        token: None,
        under: None,
    };
    let started = start(&begins);
    started.map_err(|why| format!("{}: {why}", program.display()))?;
    drop(tells);
    let mut word = String::new();
    let read = BufReader::new(told).read_line(&mut word);
    match read {
        Ok(len) if len > 0 && word.trim().is_empty() => Ok(()),
        Ok(len) if len > 0 => Err(format!("the guest does not start: {}", word.trim())),
        _ => Err(format!(
            "the guest does not start: {} says why",
            log.display()
        )),
    }
}

/// Opens `program` in the guest with `arguments`, and returns what it ended with.
pub fn open(program: &str, arguments: &[&str]) -> Result<u32, String> {
    let guest = match Guest::find()? {
        Some(guest) => guest,
        None => {
            eprintln!("the guest starts. {program} opens as soon as somebody is logged on there");
            start_guest()?;
            Guest::find()?.ok_or("the guest ended right after it began")?
        }
    };
    let arguments: Vec<String> = arguments.iter().map(|one| (*one).to_owned()).collect();
    // Without the program's own name, which the guest puts before it.
    let line = command_line("", &arguments);
    let line = line.trim_start_matches("\"\"").trim_start();
    let Ended(code) = guest.open(program, line, "", || eprintln!("{program} is open"))?;
    Ok(code)
}

/// Ends the guest, if one runs.
pub fn stop() -> Result<(), String> {
    match Guest::find()? {
        Some(guest) => guest.stop(|why| eprintln!("{why}")),
        None => Err("no guest runs".to_owned()),
    }
}
