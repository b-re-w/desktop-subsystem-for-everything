//! Starts DSL's service for a program that needs it running, and has it live on after that program.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};

/// Starts the service, and waits until it takes requests or has ended. Gives what it said of a
/// failure. Two entries opened at once may both start one: the second ends, and the first
/// takes both requests. `named` says that `state` is another folder than the user's own.
pub fn start(state: &Path, named: bool, programs: Option<&Path>) -> Result<String, String> {
    let own;
    let programs = match programs {
        Some(programs) => programs,
        None => {
            own = std::env::current_exe().map_err(|why| why.to_string())?;
            own.parent().ok_or("this program is in no folder")?
        }
    };
    let program = programs.join(format!("dsl-hostd{}", std::env::consts::EXE_SUFFIX));
    let log = state.join("dsl-hostd.log");
    let fail = |what: &Path, why: std::io::Error| format!("{}: {why}", what.display());
    std::fs::create_dir_all(state).map_err(|why| fail(state, why))?;
    let writes = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .map_err(|why| fail(&log, why))?;
    let before = writes.metadata().map_err(|why| fail(&log, why))?.len();
    let mut command = Command::new(&program);
    command
        .arg("--stay")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(writes);
    if named {
        command.arg("--state").arg(state);
    }
    apart(&mut command);
    let mut child = command.spawn().map_err(|why| fail(&program, why))?;
    let mut line = String::new();
    if let Some(output) = child.stdout.take() {
        // It says so once it takes requests; the end without that is the end of the service.
        let _ = BufReader::new(output).read_line(&mut line);
    }
    if line.trim() == "ready" {
        return Ok(String::new());
    }
    let _ = child.wait();
    let mut said = String::new();
    if let Ok(mut log) = File::open(&log) {
        let _ = log.seek(SeekFrom::Start(before));
        let _ = log.read_to_string(&mut said);
    }
    Ok(said)
}

/// Has the program live on when this one and whoever started it end.
fn apart(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A console that is not shown, which the programs it starts share.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: only makes the new process the first of a session of its own.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            })
        };
    }
}
