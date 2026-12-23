//! `dsl-hostd`: DSL's host service. It starts the one kernel process with every installed
//! distribution and DSL's parts, and stops it when its own input ends: whoever started it (the
//! `dsl` command, or the host's service manager) closes that input to stop DSL. Nothing here
//! waits on a timer.
//!
//! `dsl-hostd [--kernel-program <dsx-process-kernel>]`. By default `dsx-process-kernel` is the
//! program beside this one.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

use dsl_host_core::distros::Installed;
use dsl_host_core::kernel::{self, Distribution, Start};
use dsl_host_core::parts::{self, Running};
use dsl_host_core::{layout, places};

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("dsl-hostd: {error}");
            ExitCode::FAILURE
        }
    }
}

fn kernel_program() -> Result<PathBuf, String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.as_slice() {
        [] => {}
        [option, program] if option == "--kernel-program" => return Ok(PathBuf::from(program)),
        _ => return Err("usage: dsl-hostd [--kernel-program <dsx-process-kernel>]".to_owned()),
    }
    let here = std::env::current_exe().map_err(|e| format!("where this program is: {e}"))?;
    let name = format!("dsx-process-kernel{}", std::env::consts::EXE_SUFFIX);
    Ok(here.with_file_name(name))
}

fn run() -> Result<ExitCode, String> {
    let program = kernel_program()?;
    let state = places::state().ok_or("this user has no folder for DSL's state")?;
    let installed =
        Installed::parse(&std::fs::read_to_string(layout::installed(&state)).unwrap_or_default());
    let distributions: Vec<Distribution> = installed
        .ids()
        .iter()
        .map(|id| Distribution {
            id: id.clone(),
            folder: layout::distribution(&state, id),
        })
        .collect();
    let mut parts = parts::parts();
    let links = parts::links(&parts);
    let image = layout::kernel_image(&state);
    let first_files = layout::first_files(&state);
    let plan = kernel::plan(&Start {
        program: &program,
        image: &image,
        first_files: &first_files,
        container: None,
        distributions: &distributions,
        drives: &[],
        links: &links,
    })
    .map_err(|_| "no distribution is installed; `dsl install <distribution>` adds one")?;

    let mut child = Command::new(&plan.program)
        .args(&plan.arguments)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("starting {}: {e}", plan.program.display()))?;
    let power_button = child.stdin.take();
    let running = Running {
        distributions: installed.ids(),
        state: &state,
    };
    for part in &mut parts {
        part.started(&running);
    }
    // The end of this program's input presses the guest's power button.
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        drop(power_button);
    });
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
