//! `dsl-hostd`: DSL's host service. It starts the one kernel process with every installed
//! distribution and DSL's parts, and stops it when its own input ends: whoever started it (the
//! `dsl` command, or the host's service manager) closes that input to stop DSL. Nothing here
//! waits on a timer.
//!
//! An entry of the host's start menu starts it with `--stay` when it does not run yet: it then
//! runs until `dsl stop` or the end of the user's session, says `ready` on its output once the
//! guest was started, and keeps what the guest says in `dsl.log` of its state.
//!
//! `dsl-hostd [--state <folder>] [--report] [--stay]`. `dsx-process-kernel`, DSL's kernel and the guest's
//! first files are beside this program. `--state` names another folder than the user's own for
//! DSL's state, and with `--report` the guest says on its console what runs in each distribution
//! once it is up: both are for tests.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::process::{ChildStdin, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use dsl_host_core::kernel::{self, Distribution, Start, CONTAINER};
use dsl_host_core::lock::Lock;
use dsl_host_core::parts::{self, Running};
use dsl_host_core::{install, layout, places};
use dsx_memory::host_facts::HostFacts;

#[cfg(windows)]
use dsx_memory::host_facts::host::ComputerFacts as Facts;
#[cfg(target_os = "macos")]
use dsx_memory::host_facts::host::MacFacts as Facts;
#[cfg(target_os = "linux")]
use dsx_memory::host_facts::host::ProcFacts as Facts;

const USAGE: &str = "usage: dsl-hostd [--state <folder>] [--report] [--stay]";

/// The guest's power button: the kernel process's input, whose end presses it.
#[derive(Default)]
struct PowerButton(Mutex<(Option<ChildStdin>, bool)>);

impl PowerButton {
    fn wire(&self, input: Option<ChildStdin>) {
        let mut button = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Pressed before there was a guest: it is shut down as it starts.
        if !button.1 {
            button.0 = input;
        }
    }

    fn press(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = (None, true);
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("dsl-hostd: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let mut state: Option<PathBuf> = None;
    let (mut report, mut stay) = (false, false);
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--state") => state = Some(arguments.next().ok_or(USAGE)?.into()),
            Some("--report") => report = true,
            Some("--stay") => stay = true,
            _ => return Err(USAGE.to_owned()),
        }
    }
    let state = state
        .or_else(places::state)
        .ok_or("this user has no folder for DSL's state")?;
    let own = std::env::current_exe().map_err(|e| format!("where this program is: {e}"))?;
    let programs = own.parent().ok_or("this program is in no folder")?;
    let program = programs.join(format!(
        "dsx-process-kernel{}",
        std::env::consts::EXE_SUFFIX
    ));
    // The guest may use all the memory the computer has, as the computer's other programs may.
    let memory_mb = Facts
        .physical_memory_kb()
        .ok_or("the computer does not say how much memory it has")?
        >> 10;

    // Each user has one kernel process, whoever starts it.
    std::fs::create_dir_all(&state).map_err(|e| format!("{}: {e}", state.display()))?;
    let _running = Lock::take(&layout::running(&state))
        .map_err(|e| format!("{}: {e}", layout::running(&state).display()))?
        .ok_or("DSL already runs for this user")?;
    let installed = install::read_installed(&state);
    let distributions: Vec<Distribution> = installed
        .ids()
        .iter()
        .map(|id| Distribution {
            id: id.clone(),
            system: layout::system(&state, id),
            data: layout::data(&state, id),
        })
        .collect();
    let button = Arc::new(PowerButton::default());
    let pressing = Arc::clone(&button);
    let running = Running {
        distributions: installed.ids(),
        state: &state,
        stop: Arc::new(move || pressing.press()),
    };
    let mut parts = parts::parts();
    let given = parts::prepare(&mut parts, &running)?;
    let links = parts::links(&parts);
    let plan = kernel::plan(&Start {
        program: &program,
        image: &layout::kernel_image(programs),
        first_files: &layout::first_files(programs),
        container: CONTAINER,
        memory_mb,
        report,
        distributions: &distributions,
        drives: &[],
        links: &links,
        given: &given,
    })
    .map_err(|why| why.to_string())?;

    let mut command = Command::new(&plan.program);
    command.args(&plan.arguments).stdin(Stdio::piped());
    if stay {
        // Whoever started this program is gone long before the guest says its last.
        let path = layout::log(&state);
        let log = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let errors = log.try_clone().map_err(|e| e.to_string())?;
        command.stdout(log).stderr(errors);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("starting {}: {e}", plan.program.display()))?;
    button.wire(child.stdin.take());
    for part in &mut parts {
        part.started(&running);
    }
    if stay {
        println!("ready");
    } else {
        // The end of this program's input presses the guest's power button.
        std::thread::spawn(move || {
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
            button.press();
        });
    }
    let status = child
        .wait()
        .map_err(|e| format!("waiting for the kernel: {e}"))?;
    for part in &mut parts {
        part.stopped();
    }
    Ok(match status.code() {
        Some(0) => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(code.clamp(1, 255) as u8),
        None => ExitCode::FAILURE,
    })
}
