//! Starts a real distribution on DSL's kernel, through the service as a user's computer runs it.
//!
//! It needs what a runner builds, so it is ignored unless asked for:
//!
//! - `DSL_TEST_PROGRAMS`: a folder with `dsl`, `dsl-hostd`, `dsx-process-kernel`,
//!   `dsx-process-host`, `dsl-kernel` and `dsl-first-files.cpio`, and on Linux
//!   `dsx-process-guard` with the privileges an installation gives it;
//! - `DSL_TEST_IMAGE`: the image of the distribution as its publisher made it;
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
    let image = given("DSL_TEST_IMAGE");
    let state = std::env::var_os("DSL_TEST_STATE")
        .map_or_else(|| env!("CARGO_TARGET_TMPDIR").into(), PathBuf::from)
        .join(name);
    let _ = std::fs::remove_dir_all(&state);
    let installed = program(programs, "dsl")
        .arg("--state")
        .arg(&state)
        .args(["install", "--image"])
        .arg(&image)
        .arg(id)
        .status()
        .unwrap();
    assert!(installed.success());
    state
}

/// Has the distribution see a folder of the host, before DSL runs or while it does.
fn share(programs: &Path, state: &Path, id: &str, folder: &Path) {
    let shared = program(programs, "dsl")
        .arg("--state")
        .arg(state)
        .args(["share", id])
        .arg(folder)
        .arg("on")
        .status()
        .unwrap();
    assert!(shared.success());
}

/// The devices in a distribution's `/dev` that lead to the host's programs, and why each is there.
/// Only root opens them ([`l_fr6_a_shell_opens_in_the_distribution_and_starts_dsl_when_it_does_not_run`]
/// looks). What the host tells the guest's first program goes over others, which must not be here:
/// who opened one of those would be taken for that program.
fn devices_of_the_host(id: &str) -> Vec<String> {
    // The distribution's own service opens it, for each connection that shows this distribution's
    // files, and no other's, to the user's programs on the host. Only Windows shows the
    // guests' files so (at `\\dsx`), and no other host has anything for the service to talk to.
    let files = cfg!(windows).then(|| format!("host-dsl-files-{id}"));
    // The distribution's own service says over it which app a sound is of, and hears how loud the
    // user has it. It has no part in the sound itself.
    files.into_iter().chain(["host-dsl-sound".into()]).collect()
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr3_l_nfr1_a_distribution_comes_up_and_runs_only_what_an_app_needs() {
    let programs = given("DSL_TEST_PROGRAMS");
    let id = std::env::var("DSL_TEST_DISTRIBUTION").expect("DSL_TEST_DISTRIBUTION is not set");
    let state = installed(&programs, "boot", &id);
    // The distribution unmounts it as it powers off, as it does all of its file systems.
    let shared = state.join("shared-by-the-test");
    std::fs::create_dir(&shared).unwrap();
    share(&programs, &state, &id, &shared);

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
    id: String,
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

    /// Runs a command that must succeed. When it does not, everything that may say why is shown:
    /// the package tools' own logs, the units that failed, the journal and the kernel's log.
    fn must(&self, command: &[&str]) -> String {
        let done = self.run(command);
        if !done.status.success() {
            self.look_around();
            panic!("{command:?} ended with {}", done.status);
        }
        String::from_utf8_lossy(&done.stdout).into_owned()
    }

    /// Has the kernel's log say which program ended by a fault, and where.
    fn say_faults(&self) {
        self.must(&["sysctl", "--write", "kernel.print-fatal-signals=1"]);
    }

    fn look_around(&self) {
        for look in [
            "tail -n 100 /var/log/apt/term.log /var/log/dpkg.log",
            "dpkg --audit",
            "systemctl --failed --no-pager; systemctl list-jobs --no-pager",
            "journalctl --boot --no-pager --lines 300",
            "dmesg | tail -n 100",
            "date; df -h; cat /proc/meminfo; ps -ef",
        ] {
            self.run(&["sh", "-c", look]);
        }
    }

    /// Has the distribution see the folder `name` that this makes in the test's state, and gives
    /// it with where the distribution has it.
    fn share(&self, name: &str) -> (PathBuf, String) {
        let folder = self.state.join(name);
        std::fs::create_dir(&folder).unwrap();
        share(&self.programs, &self.state, &self.id, &folder);
        let mounts = self.must(&["findmnt", "--noheadings", "--output=TARGET", "--list"]);
        let end = format!("/{name}");
        let place = mounts.lines().map(str::trim).find(|it| it.ends_with(&end));
        (folder, place.expect("it is not mounted").to_owned())
    }

    /// Fetches the lists of packages, all of them.
    fn update(&self) {
        let text = self.must(&["apt-get", "-o", "Acquire::Retries=0", "update"]);
        // It ends with 0 even when it reached nothing.
        if !text.contains("Get:") || text.contains("Err:") {
            self.look_around();
            panic!("apt-get update did not get every list: {text}");
        }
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
    Shell {
        programs,
        state,
        id,
    }
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr6_a_shell_opens_in_the_distribution_and_starts_dsl_when_it_does_not_run() {
    let shell = shell("shell");
    let said = |done: &Output| String::from_utf8_lossy(&done.stdout).trim().to_owned();

    // DSL does not run yet.
    let uname = shell.run(&["uname", "-r"]);
    assert_eq!(uname.status.code(), Some(0));
    assert!(said(&uname).starts_with(|c: char| c.is_ascii_digit()));
    shell.say_faults();
    let seven = shell.run(&["sh", "-c", "exit 7"]);
    assert_eq!(seven.status.code(), Some(7));
    // The two outputs stay apart, and the shell is root's in the distribution.
    let both = shell.run(&["sh", "-c", "id -un; pwd; cat /proc/1/comm; echo wrong >&2"]);
    assert_eq!(said(&both), "root\n/root\nsystemd");
    assert_eq!(String::from_utf8_lossy(&both.stderr).trim(), "wrong");

    let devices = shell.must(&["sh", "-c", "stat --format='%n %a %U' /dev/host-dsl*"]);
    let expected: Vec<String> = devices_of_the_host(&shell.id)
        .iter()
        .map(|name| format!("/dev/{name} 600 root"))
        .collect();
    assert_eq!(devices.lines().collect::<Vec<_>>(), expected);

    // The user unmounts a folder of the host as any other file system. What was written in another
    // one right before the distribution powers off is the host's.
    let (_, unmounted) = shell.share("test-unmounted");
    shell.must(&["umount", &unmounted]);
    let (kept, place) = shell.share("test-kept");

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

    let write = r#"
import mmap, sys
with open(sys.argv[1] + "/mapped", "wb+") as file:
    file.truncate(8192)
    pages = mmap.mmap(file.fileno(), 8192)
    pages[:] = b"m" * 8192
    with open(sys.argv[1] + "/written", "wb") as other:
        other.write(b"w" * 5000)
"#;
    shell.must(&["python3", "-c", write, &place]);
    let log = layout::log(&shell.state);
    drop(shell);
    let read = |name: &str| std::fs::read(kept.join(name)).unwrap();
    assert!(read("mapped") == [b'm'; 8192]);
    assert!(read("written") == [b'w'; 5000]);
    let log = String::from_utf8_lossy(&std::fs::read(log).unwrap()).into_owned();
    assert!(!log.contains("Failed unmounting"), "{log}");
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn x_fr7_l_fr6_a_distribution_reaches_the_network_and_its_names() {
    let shell = shell("net");
    shell.say_faults();
    // What there is, for a failure to be read from.
    for look in [
        "ls -l /etc/resolv.conf; cat /etc/resolv.conf",
        "cat /proc/net/dev /proc/net/route",
        "ip address; ip route",
        "systemctl --failed --no-pager",
    ] {
        shell.run(&["sh", "-c", look]);
    }
    let names = shell.must(&["getent", "ahosts", "archive.ubuntu.com"]);
    assert!(names.contains("STREAM"), "{names}");

    // A server's certificate holds between two dates, so the distribution's clock is the host's.
    let host = || {
        let now = std::time::SystemTime::now();
        now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
    };
    let before = host();
    let clock: u64 = shell.must(&["date", "+%s"]).trim().parse().unwrap();
    assert!((before..=host()).contains(&clock), "{before} and {clock}");
    let page = shell.must(&[
        "curl",
        "--fail",
        "--silent",
        "--show-error",
        "--verbose",
        "https://cloud-images.ubuntu.com/releases/noble/release/SHA256SUMS",
    ]);
    assert!(page.contains("ubuntu-24.04-server-cloudimg"), "{page}");

    shell.update();
}

/// What a user develops in the distribution opens at `localhost` in the host's browser, also a server
/// that listens there alone, as those of developers' tools do. The servers are a service of the
/// distribution's systemd, which says it started once they listen.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn x_fr7_a_server_in_a_distribution_is_reached_at_the_hosts_localhost() {
    use std::io::Read;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
    const LIMIT: Duration = Duration::from_secs(60);

    // A program of the host has a port that the distribution's server wants too.
    let taken = SocketAddr::from((Ipv4Addr::LOCALHOST, 3005));
    let host = TcpListener::bind(taken).unwrap();

    let shell = shell("localhost");
    shell.say_faults();
    // Those at localhost alone have the same ports the second time, as when a developer starts a
    // server again at once.
    for (every, killed) in [(3010, false), (3020, true)] {
        let server = format!(
            "import os, socket, threading; \
             new = socket.create_server; six = socket.AF_INET6; \
             places = [new(('0.0.0.0', {every})), new(('::', {}), family=six), \
             new(('::', {}), family=six, dualstack_ipv6=True), \
             new(('127.0.0.1', 3003)), new(('::1', 3004), family=six), new(('127.0.0.1', 3005))]; \
             os.fork() and os._exit(0); \
             [threading.Thread(target=lambda place=place: \
             [place.accept()[0].sendall(b'inside') for _ in iter(int, 1)]).start() \
             for place in places]",
            every + 1,
            every + 2
        );
        shell.must(&[
            "systemd-run",
            "--unit=dsl-test-server",
            "--service-type=forking",
            "python3",
            "-c",
            &server,
        ]);
        let places = [
            SocketAddr::from((Ipv4Addr::LOCALHOST, every)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, every + 1)),
            SocketAddr::from((Ipv4Addr::LOCALHOST, every + 2)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, every + 2)),
            SocketAddr::from((Ipv4Addr::LOCALHOST, 3003)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, 3004)),
        ];
        // The distribution's own list has each server once, where it listens.
        let listens = shell.must(&["ss", "--no-header", "--listening", "--tcp", "--numeric"]);
        let mut listens: Vec<&str> = (listens.lines())
            .filter_map(|line| line.split_whitespace().nth(3))
            .filter(|at| {
                let port = at.rsplit_once(':').and_then(|(_, port)| port.parse().ok());
                port.is_some_and(|port: u16| (3000..3030).contains(&port))
            })
            .collect();
        listens.sort_unstable();
        let mut expected = [
            format!("0.0.0.0:{every}"),
            format!("[::]:{}", every + 1),
            format!("*:{}", every + 2),
            "127.0.0.1:3003".into(),
            "[::1]:3004".into(),
            "127.0.0.1:3005".into(),
        ];
        expected.sort_unstable();
        assert_eq!(listens, expected);
        for at in places {
            let mut reached = TcpStream::connect_timeout(&at, LIMIT)
                .unwrap_or_else(|why| panic!("the server at {at} was not reached: {why}"));
            reached.set_read_timeout(Some(LIMIT)).unwrap();
            let mut said = String::new();
            reached.read_to_string(&mut said).unwrap();
            assert_eq!(said, "inside", "what {at} said");
        }
        // The port the host's program has is still that program's on the host, and the server's
        // in the distribution.
        let asks = "import socket; print(socket.create_connection(('127.0.0.1', 3005)).recv(9))";
        assert_eq!(shell.must(&["python3", "-c", asks]).trim(), "b'inside'");
        let reached = TcpStream::connect_timeout(&taken, LIMIT).unwrap();
        let (_, whose) = host.accept().unwrap();
        assert_eq!(whose, reached.local_addr().unwrap());

        if killed {
            // It has no time to close anything itself.
            let kill = [
                "systemctl",
                "kill",
                "--signal=KILL",
                "dsl-test-server.service",
            ];
            shell.must(&kill);
        }
        // This returns once no process of it is left.
        shell.must(&["systemctl", "stop", "dsl-test-server.service"]);
        for at in places {
            let reached = TcpStream::connect_timeout(&at, LIMIT);
            assert!(reached.is_err(), "{at} is still there after the server");
        }
    }
}

/// As a user installs a program: `at` has a service, whose files its maintainer script gives to
/// another user before it has systemd start it, and `hello` is a program alone, installed from a
/// shell that a user types in.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr3_l_fr6_apt_installs_packages_and_their_programs_and_services_run() {
    let shell = shell("apt");
    shell.say_faults();
    shell.update();
    shell.must(&["apt-get", "install", "--yes", "at"]);
    let about = shell.must(&["dpkg-query", "--status", "at"]);
    assert!(about.contains("Status: install ok installed"), "{about}");
    // What the maintainer script did.
    let owner = shell.must(&["stat", "--format=%U", "/var/spool/cron/atjobs"]);
    assert_eq!(owner.trim(), "daemon");
    shell.must(&["systemctl", "status", "--no-pager", "atd.service"]);
    // The program runs, and so does its service: it is told of the job, and does it at once.
    let job = "mkfifo /tmp/done && echo 'echo did-it > /tmp/done' | at now";
    shell.must(&["sh", "-c", job]);
    let did = shell.must(&["timeout", "60", "cat", "/tmp/done"]);
    assert_eq!(did.trim(), "did-it");

    let state = shell.state.to_str().unwrap();
    let mut window = terminal::Terminal::start(
        &shell
            .programs
            .join(format!("dsl{}", std::env::consts::EXE_SUFFIX)),
        &["--state", state, "shell"],
        (30, 100),
    );
    window.type_in("apt install hello; echo installed-$?; hello\r");
    window.until("installed-0", Duration::from_secs(180));
    window.until("Hello, world!", Duration::from_secs(60));
    window.type_in("exit\r");
    assert_eq!(window.end(), 0);

    // It goes away as it came, and no package is left half done.
    shell.must(&["apt-get", "purge", "--yes", "at", "hello"]);
    assert_eq!(shell.must(&["dpkg", "--audit"]), "");
}
