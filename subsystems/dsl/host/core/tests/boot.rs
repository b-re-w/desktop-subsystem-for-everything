//! Starts a real distribution on DSL's kernel, through the service as a user's computer runs it.
//!
//! It needs what a runner builds, so it is ignored unless asked for:
//!
//! - `DSL_TEST_PROGRAMS`: a folder with `dsl`, `dsl-hostd`, `dsx-process-kernel`,
//!   `dsx-process-host`, `dsl-kernel` and `dsl-first-files.cpio`;
//! - `DSL_TEST_SYSTEM`: the distribution's user space (`system.erofs`);
//! - `DSL_TEST_DISTRIBUTION`: its id.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What may run while no app window is open: systemd, the journal and D-Bus.
const ALWAYS: [&str; 3] = ["systemd", "systemd-journal", "dbus-daemon"];

fn given(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set")))
}

fn program(programs: &Path, name: &str) -> Command {
    Command::new(programs.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
}

/// Runs the guest until `id` said all that runs in it, then ends the service's input, which is
/// the guest's power button. Gives what the guest said, once it powered off by itself.
fn run(programs: &Path, state: &Path, id: &str) -> Vec<String> {
    let mut service = program(programs, "dsl-hostd")
        .arg("--state")
        .arg(state)
        .arg("--report")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the service starts");
    let mut power_button = service.stdin.take();
    let mut said = Vec::new();
    let mut output = BufReader::new(service.stdout.take().unwrap());
    let mut line = Vec::new();
    while output.read_until(b'\n', &mut line).unwrap() != 0 {
        let text = String::from_utf8_lossy(&line).trim_end().to_owned();
        println!("{text}");
        if text.contains(&format!("dsl-init: {id} said all it runs")) {
            power_button = None;
        }
        said.push(text);
        line.clear();
    }
    let up = power_button.is_none();
    let status = service.wait().unwrap();
    assert!(up, "{id} did not come up");
    assert!(status.success(), "the kernel ended with {status}");
    said
}

/// The processes the guest said `id` runs: each one's number and name.
fn processes(said: &[String], id: &str) -> Vec<(u32, String)> {
    let start = format!("dsl-init: {id} runs ");
    said.iter()
        .filter_map(|line| line.split_once(&start))
        .map(|(_, process)| {
            let (number, name) = process.split_once(' ').unwrap();
            (number.parse().unwrap(), name.to_owned())
        })
        .collect()
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's user space"]
fn l_fr3_l_nfr1_a_distribution_comes_up_and_runs_only_what_an_app_needs() {
    let programs = given("DSL_TEST_PROGRAMS");
    let system = given("DSL_TEST_SYSTEM");
    let id = std::env::var("DSL_TEST_DISTRIBUTION").expect("DSL_TEST_DISTRIBUTION is not set");
    let state = Path::new(env!("CARGO_TARGET_TMPDIR")).join("dsl-boot");
    let _ = std::fs::remove_dir_all(&state);
    let folder = state.join("distros").join(&id).join("system");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(&system, folder.join("system.erofs")).unwrap();
    let installed = program(&programs, "dsl")
        .arg("--state")
        .arg(&state)
        .args(["install", &id])
        .status()
        .unwrap();
    assert!(installed.success());

    // The first start makes the file system of the user's disk, and the second finds it.
    for start in ["first", "second"] {
        let said = run(&programs, &state, &id);
        assert!(
            said.iter()
                .any(|line| line.contains(&format!("dsl-init: {id} powered off"))),
            "the {start} start did not power off by its systemd"
        );
        let failed: Vec<_> = said.iter().filter(|line| line.contains("FAILED")).collect();
        assert!(failed.is_empty(), "units failed: {failed:#?}");
        assert!(
            !said.iter().any(|line| line.contains("finalrd.service")),
            "finalrd ran, whose files nothing in a container uses"
        );
        let running = processes(&said, &id);
        assert_eq!(
            running.first(),
            Some(&(1, "systemd".to_owned())),
            "systemd is not the first process: {running:?}"
        );
        let more: Vec<_> = running
            .iter()
            .filter(|(_, name)| !ALWAYS.contains(&name.as_str()))
            .collect();
        assert!(more.is_empty(), "running with no app open: {more:?}");
    }
    std::fs::remove_dir_all(&state).unwrap();
}
