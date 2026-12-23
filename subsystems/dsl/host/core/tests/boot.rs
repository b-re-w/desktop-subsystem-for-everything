//! Starts a real distribution on DSL's kernel, through the service as a user's computer runs it.
//!
//! It needs what a runner builds, so it is ignored unless asked for:
//!
//! - `DSL_TEST_PROGRAMS`: a folder with `dsl`, `dsl-hostd`, `dsx-process-kernel`,
//!   `dsx-process-host`, `dsl-kernel` and `dsl-first-files.cpio`, and on Linux
//!   `dsx-process-guard` with the privileges an installation gives it;
//! - `DSL_TEST_SYSTEM`: the distribution's user space (`system.erofs`);
//! - `DSL_TEST_DISTRIBUTION`: its id;
//! - `DSL_TEST_STATE`: a folder for DSL's state, whose name must be short on Linux, where the
//!   name of a socket is at most 107 bytes. Without it, a folder of the build's.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use dsl_host_core::{layout, starting};

mod terminal;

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

/// A folder for DSL's state with the distribution installed in it.
fn installed(programs: &Path, name: &str, id: &str) -> PathBuf {
    let system = given("DSL_TEST_SYSTEM");
    let state = std::env::var_os("DSL_TEST_STATE")
        .map_or_else(|| env!("CARGO_TARGET_TMPDIR").into(), PathBuf::from)
        .join(name);
    let _ = std::fs::remove_dir_all(&state);
    let folder = state.join("distros").join(id).join("system");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(&system, folder.join("system.erofs")).unwrap();
    let installed = program(programs, "dsl")
        .arg("--state")
        .arg(&state)
        .args(["install", id])
        .status()
        .unwrap();
    assert!(installed.success());
    state
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's user space"]
fn l_fr3_l_nfr1_a_distribution_comes_up_and_runs_only_what_an_app_needs() {
    let programs = given("DSL_TEST_PROGRAMS");
    let id = std::env::var("DSL_TEST_DISTRIBUTION").expect("DSL_TEST_DISTRIBUTION is not set");
    let state = installed(&programs, "boot", &id);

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

/// `dsl shell` with the state of a test, which leaves DSL running for the next one.
struct Shell {
    programs: PathBuf,
    state: PathBuf,
}

impl Shell {
    fn run(&self, command: &[&str]) -> Output {
        let done = program(&self.programs, "dsl")
            .arg("--state")
            .arg(&self.state)
            .args(["shell", "--"])
            .args(command)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        println!(
            "{command:?}: {}\n{}{}",
            done.status,
            String::from_utf8_lossy(&done.stdout),
            String::from_utf8_lossy(&done.stderr)
        );
        done
    }

    /// Returns once a `sleep` of the distribution's sleeps in the guest's kernel.
    fn wait_for_sleep(&self) {
        let end = Instant::now() + Duration::from_secs(60);
        while !self
            .run(&["ps", "-C", "sleep", "-o", "stat="])
            .stdout
            .starts_with(b"S")
        {
            assert!(Instant::now() < end, "sleep does not sleep");
        }
    }
}

impl Drop for Shell {
    /// Shuts the distribution down, which ends DSL, and says what DSL said meanwhile.
    fn drop(&mut self) {
        self.run(&["systemctl", "poweroff"]);
        if let Ok(Some(mut service)) = starting::Service::connect(&self.state) {
            let _ = service.watch(|_| false);
        }
        let log = std::fs::read(layout::log(&self.state)).unwrap_or_default();
        println!("== dsl.log\n{}", String::from_utf8_lossy(&log));
        println!("== {}", starting::last_end(&self.state));
    }
}

fn shell(name: &str) -> Shell {
    let programs = given("DSL_TEST_PROGRAMS");
    let id = std::env::var("DSL_TEST_DISTRIBUTION").expect("DSL_TEST_DISTRIBUTION is not set");
    let state = installed(&programs, name, &id);
    Shell { programs, state }
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's user space"]
fn l_fr6_a_shell_opens_in_the_distribution_and_starts_dsl_when_it_does_not_run() {
    let shell = shell("shell");
    let said = |done: &Output| String::from_utf8_lossy(&done.stdout).trim().to_owned();

    // DSL does not run yet.
    let uname = shell.run(&["uname", "-r"]);
    assert_eq!(uname.status.code(), Some(0));
    assert!(said(&uname).starts_with(|c: char| c.is_ascii_digit()));
    let seven = shell.run(&["sh", "-c", "exit 7"]);
    assert_eq!(seven.status.code(), Some(7));
    // The two outputs stay apart, and the shell is root's in the distribution.
    let both = shell.run(&["sh", "-c", "id -un; pwd; cat /proc/1/comm; echo wrong >&2"]);
    assert_eq!(said(&both), "root\n/root\nsystemd");
    assert_eq!(String::from_utf8_lossy(&both.stderr).trim(), "wrong");

    // The way to the service is the guest's first program's alone.
    assert!(!said(&shell.run(&["ls", "/dev"])).contains("host-dsl"));

    // What it is given on its input comes out as it was, to the last byte.
    let bytes: Vec<u8> = (0..300_000u32).map(|n| (n * 7 % 251) as u8).collect();
    let mut cat = program(&shell.programs, "dsl")
        .arg("--state")
        .arg(&shell.state)
        .args(["shell", "--", "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = cat.stdin.take().unwrap();
    let given = bytes.clone();
    let writing = std::thread::spawn(move || std::io::Write::write_all(&mut input, &given));
    let cat = cat.wait_with_output().unwrap();
    writing.join().unwrap().unwrap();
    assert!(cat.stdout == bytes, "{} bytes came back", cat.stdout.len());
    assert_eq!(cat.status.code(), Some(0));

    let soon = Duration::from_secs(60);
    let state = shell.state.to_str().unwrap();
    let mut window = terminal::Terminal::start(
        &shell
            .programs
            .join(format!("dsl{}", std::env::consts::EXE_SUFFIX)),
        &["--state", state, "shell"],
        (30, 100),
    );
    window.type_in("echo size-$(stty size | tr ' ' x)\r");
    window.until("size-30x100", soon);
    window.resize(41, 117);
    // The size reaches the shell on its own way, so it is asked for until it is there.
    window
        .type_in("until [ \"$(stty size)\" = '41 117' ]; do sleep 0.1; done; echo now-$((40+1))\r");
    window.until("now-41", soon);
    // The program says that it runs, so it has the terminal, before a signal is sent to it: first
    // from another shell, then by Ctrl+C.
    let sleeps = "sh -c 'echo runs-$((1+1)); exec sleep 1000'\r";
    window.type_in(sleeps);
    window.until("runs-2", soon);
    shell.wait_for_sleep();
    let killed = shell.run(&["pkill", "-INT", "-x", "sleep"]);
    assert_eq!(killed.status.code(), Some(0));
    window.type_in("echo killed-$?\r");
    window.until("killed-130", soon);
    window.type_in(sleeps);
    window.until("runs-2", soon);
    shell.wait_for_sleep();
    window.type_in("\x03");
    window.type_in("echo code-$?\r");
    window.until("code-130", soon);
    window.type_in("exit 3\r");
    assert_eq!(window.end(), 3);
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's user space"]
fn l_fr6_a_distribution_reaches_the_network_and_its_names() {
    let shell = shell("net");
    // What there is, for a failure to be read from.
    for look in [
        "ls -l /etc/resolv.conf; cat /etc/resolv.conf",
        "cat /proc/net/dev /proc/net/route",
        "getent hosts archive.ubuntu.com",
        "systemctl --failed --no-pager",
    ] {
        shell.run(&["sh", "-c", look]);
    }
    let update = shell.run(&["apt-get", "-o", "Acquire::Retries=0", "update"]);
    let text = String::from_utf8_lossy(&update.stdout).into_owned();
    assert_eq!(update.status.code(), Some(0));
    // It ends with 0 even when it reached nothing.
    assert!(text.contains("Get:") && !text.contains("Err:"), "{text}");
}
