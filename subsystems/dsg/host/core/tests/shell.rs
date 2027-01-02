//! The whole of DSG, from a request for a shell to the guest's programs and back: the service, the kernel,
//! the guest's system and the user's disk.
//!
//! It needs an installation, whose folder DSG_TEST_PROGRAMS says, and the computer's hypervisor. Without
//! the first it says so and passes. The state is the test's own, apart from the user's.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dsg_host_core::{places, starting};
use dsx_files::lock::Lock;
use dsx_process::console::TerminalInput;
use dsx_process::shell_client::{ShellInput, ShellReply, ShellStream};
use dsx_process::terminal::ShellSpec;

/// Longer than all of it takes on a slow computer: what does not come by then does not come.
const AT_MOST: Duration = Duration::from_secs(120);

/// How much the guest said, for whoever watches that it goes on.
static CAME: AtomicU64 = AtomicU64::new(0);

/// What the shell of `stream` says next.
fn next(stream: &mut ShellStream) -> ShellReply {
    let reply = stream.reply().unwrap();
    CAME.fetch_add(1, Ordering::Relaxed);
    reply
}

struct Shell {
    stream: ShellStream,
    input: ShellInput,
    said: String,
    /// All of it, for when something does not come.
    all: String,
}

/// What a command said and how it ended.
#[derive(Debug, Default, PartialEq)]
struct Said {
    output: String,
    errors: String,
    code: i32,
}

struct Dsg {
    programs: PathBuf,
    state: PathBuf,
}

impl Dsg {
    fn open(&self, command: &[&str], pty: bool) -> Shell {
        let spec = ShellSpec {
            command: command.iter().map(|word| (*word).to_owned()).collect(),
            rows: 30,
            cols: 100,
            pty,
        };
        let connection =
            starting::shell(&self.state, &self.programs, &spec).unwrap_or_else(|why| {
                let log = std::fs::read(places::kernel_log(&self.state)).unwrap_or_default();
                let log = String::from_utf8_lossy(&log);
                let from = log.char_indices().rev().nth(3000).map_or(0, |(at, _)| at);
                panic!(
                    "{command:?}: {why}\nthe kernel said last:\n{}",
                    &log[from..]
                )
            });
        let stream = ShellStream::new(connection);
        Shell {
            input: stream.input().unwrap(),
            stream,
            said: String::new(),
            all: String::new(),
        }
    }

    /// A shell in a terminal that answered once, with which `work` was done.
    fn terminal(&self, work: &dyn Fn(&mut Shell)) -> Shell {
        let mut shell = self.open(&[], true);
        shell.types("echo is-$((6 * 7))\n");
        shell.until("is-42");
        work(&mut shell);
        shell
    }

    /// Runs `command` with `input`, without a terminal.
    fn run(&self, command: &[&str], input: &str) -> Said {
        let mut shell = self.open(command, false);
        shell.input.write(input.as_bytes()).unwrap();
        shell.input.end().unwrap();
        let (mut output, mut errors) = (Vec::new(), Vec::new());
        loop {
            match next(&mut shell.stream) {
                ShellReply::Output { data, stderr: true } => errors.extend(data),
                ShellReply::Output { data, .. } => output.extend(data),
                ShellReply::Exited { code, error } => {
                    assert_eq!(error, None, "{command:?}");
                    let text = |bytes| String::from_utf8(bytes).unwrap();
                    return Said {
                        output: text(output),
                        errors: text(errors),
                        code,
                    };
                }
            }
        }
    }

    /// Waits until the kernel of the last shell ended, as the next service does.
    fn ends(&self) {
        drop(Lock::wait(&places::running(&self.state)).unwrap());
    }
}

impl Shell {
    fn types(&self, text: &str) {
        self.input.write(text.as_bytes()).unwrap();
    }

    /// Reads until the terminal shows `text`, and forgets all up to there.
    fn until(&mut self, text: &str) {
        loop {
            if let Some(at) = self.said.find(text) {
                self.said.drain(..at + text.len());
                return;
            }
            match next(&mut self.stream) {
                ShellReply::Output { data, .. } => {
                    let data = String::from_utf8_lossy(&data);
                    self.said += &data;
                    self.all += &data;
                }
                ended => panic!("{text:?} did not come before {ended:?}: {:?}", self.all),
            }
        }
    }

    fn code(mut self) -> i32 {
        loop {
            if let ShellReply::Exited { code, error } = next(&mut self.stream) {
                assert_eq!(error, None);
                return code;
            }
        }
    }
}

fn dsg() -> Option<Dsg> {
    let Some(programs) = std::env::var_os("DSG_TEST_PROGRAMS") else {
        eprintln!("skipped: DSG_TEST_PROGRAMS names no installation");
        return None;
    };
    let state = std::env::temp_dir().join(format!("dsg-shell-test-{}", std::process::id()));
    std::fs::create_dir_all(&state).unwrap();
    // The service that this starts has it too.
    // SAFETY: nothing else of this process reads or writes its variables yet.
    unsafe { std::env::set_var(dsg_host_core::service::ALSO, "dsx_tells=2") };
    Some(Dsg {
        programs: Path::new(&programs).to_owned(),
        state,
    })
}

/// What is wrong, all of it: one start of the guest is to say as much as it can.
#[derive(Default)]
struct Wrong(Vec<String>);

/// Keeps what a kernel that failed said last, each under a number of its own, in the folder that
/// DSG_TEST_LOGS names.
fn keep_log(dsg: &Dsg) {
    static KEPT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let failed = places::failed_log(&dsg.state);
    let Some(folder) = std::env::var_os("DSG_TEST_LOGS").filter(|_| failed.exists()) else {
        return;
    };
    let number = KEPT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let kept = Path::new(&folder).join(format!("kernel-failed-{number}.log"));
    match std::fs::rename(&failed, &kept) {
        Ok(()) => eprintln!("the kernel failed: {} says why", kept.display()),
        Err(why) => eprintln!("{}: {why}", kept.display()),
    }
}

impl Wrong {
    fn is<T: PartialEq + std::fmt::Debug>(&mut self, what: &str, found: T, expected: T) {
        if found != expected {
            self.0
                .push(format!("{what}: {found:?}, and not {expected:?}"));
        }
    }

    /// Runs `work`, whose panic is one more thing that is wrong.
    fn part(&mut self, what: &str, work: impl FnOnce(&mut Wrong)) {
        // For one that waits for what does not come.
        eprintln!("{what}");
        let mut inside = Wrong::default();
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&mut inside)));
        self.0.append(&mut inside.0);
        if let Err(why) = done {
            let why = (why.downcast_ref::<String>().cloned())
                .or_else(|| why.downcast_ref::<&str>().map(|why| (*why).to_owned()));
            self.0.push(format!(
                "{what}: {}",
                why.unwrap_or_else(|| "a panic".into())
            ));
        }
    }
}

/// Has a program run in the foreground that said so. What is typed may be shown twice, by the terminal and by
/// the shell's editor, so what says that it runs is nothing that was typed.
fn starts(shell: &mut Shell, command: &str) {
    shell.types(&format!("sh -c 'echo re$((1 + 1))dy; exec {command}'\n"));
    shell.until("re2dy");
}

/// As [`Wrong::part`], and keeps why the kernel failed, if that is what went wrong.
fn part(wrong: &mut Wrong, dsg: &Dsg, what: &str, work: impl FnOnce(&mut Wrong)) {
    let before = wrong.0.len();
    wrong.part(what, work);
    // Another shell is open, so the kernel only ends when it fails. Its service keeps the log then.
    if (wrong.0[before..].iter()).any(|it| it.contains("DSG shut down")) {
        dsg.ends();
        keep_log(dsg);
    }
}

/// Interrupting, stopping and continuing what runs in a terminal, and the end of what is typed for it.
fn stopping(wrong: &mut Wrong, dsg: &Dsg) {
    // What is typed for a program that reads it comes back twice: from the terminal, and from the program.
    let reads = |shell: &mut Shell| {
        starts(shell, "cat");
        shell.types("first\n");
        shell.until("first");
        shell.until("first");
    };
    part(wrong, dsg, "Ctrl+C", |_| {
        dsg.terminal(&|shell| {
            reads(shell);
            shell.types("\x03");
            shell.types("echo code-$?\n");
            shell.until("code-130");
        });
    });
    part(wrong, dsg, "Ctrl+Z and fg", |_| {
        dsg.terminal(&|shell| {
            starts(shell, "sleep 100");
            shell.types("\x1a");
            shell.until("suspended");
            shell.types("fg\n");
            shell.until("continued");
            shell.types("\x03");
            shell.types("echo code-$?\n");
            shell.until("code-130");
        });
    });
    // A read of the terminal that was stopped is an interrupted call on a Mac too once it goes on, and its
    // cat ends with that (https://go.dev/issue/37329, and step 4 of Go's signal_cgo_test.go).
    part(
        wrong,
        dsg,
        "Ctrl+Z and fg of what reads the terminal",
        |_| {
            dsg.terminal(&|shell| {
                reads(shell);
                shell.types("\x1a");
                shell.until("suspended");
                shell.types("fg\n");
                shell.until("continued");
                shell.until("Interrupted system call");
                shell.types("echo code-$?\n");
                shell.until("code-1");
            });
        },
    );
    part(wrong, dsg, "Ctrl+D", |_| {
        dsg.terminal(&|shell| {
            reads(shell);
            shell.types("\x04");
            shell.types("echo code-$?\n");
            shell.until("code-0");
        });
    });
}

/// Ends the test when nothing comes for too long, for as long as what this gives is there.
fn watched(dsg: &Dsg) -> std::sync::mpsc::Sender<()> {
    let (over, still) = std::sync::mpsc::channel::<()>();
    let state = dsg.state.clone();
    std::thread::spawn(move || {
        use std::sync::mpsc::RecvTimeoutError::Timeout;
        let mut before = CAME.load(Ordering::Relaxed);
        while still.recv_timeout(AT_MOST) == Err(Timeout) {
            let now = CAME.load(Ordering::Relaxed);
            if std::mem::replace(&mut before, now) != now {
                continue;
            }
            let log = places::kernel_log(&state);
            eprintln!(
                "nothing came for {AT_MOST:?}; where each thread of the guest is, {} says",
                log.display()
            );
            std::process::exit(101);
        }
    });
    over
}

/// The same again and again, to find what goes wrong only now and then: DSG_TEST_TIMES says how often.
#[test]
#[ignore = "it takes minutes"]
fn g_fr1_a_terminals_signals_work_every_time() {
    let Some(dsg) = dsg() else {
        return;
    };
    let over = watched(&dsg);
    let times = std::env::var("DSG_TEST_TIMES").map_or(50, |times| times.parse().unwrap());
    let beside = dsg.open(&["/bin/cat"], false);
    let mut wrong = Wrong::default();
    for time in 1..=times {
        let before = wrong.0.len();
        stopping(&mut wrong, &dsg);
        let found = wrong.0.len() - before;
        (wrong.0[before..].iter_mut()).for_each(|it| *it = format!("time {time}: {it}"));
        eprintln!(
            "{time} of {times}: {found} wrong, {} until now",
            wrong.0.len()
        );
    }
    drop(beside);
    dsg.ends();
    drop(over);
    assert!(wrong.0.is_empty(), "{}", wrong.0.join("\n"));
    std::fs::remove_dir_all(&dsg.state).unwrap();
}

/// Everything in one test: a computer may have room for one guest at a time.
#[test]
fn g_fr1_a_shell_of_the_guest_works_as_on_a_mac() {
    let Some(dsg) = dsg() else {
        return;
    };
    let over = watched(&dsg);
    let mut wrong = Wrong::default();

    wrong.part("a command", |wrong| {
        let began = Instant::now();
        let said = dsg.run(&["/bin/sh", "-c", "echo out; echo wrong >&2; exit 5"], "");
        eprintln!(
            "the first command took {} ms, with the start of the kernel",
            began.elapsed().as_millis()
        );
        let expected = Said {
            output: "out\n".to_owned(),
            errors: "wrong\n".to_owned(),
            code: 5,
        };
        wrong.is("a command", said, expected);
        dsg.ends();
    });
    wrong.part("what is written stays", |wrong| {
        let wrote = dsg.run(&["/bin/sh", "-c", "cat > ~/kept; sync"], "a line\n");
        wrong.is("writing a file", wrote, Said::default());
        dsg.ends();
        let read = dsg.run(&["/bin/sh", "-c", "cat ~/kept"], "");
        wrong.is(
            "a file once the kernel ended",
            read.output,
            "a line\n".into(),
        );
        dsg.ends();
    });
    wrong.part("the same user everywhere", |wrong| {
        const SAYS: &str = "echo \"[$HOME $USER $LOGNAME $SHELL $PATH $PWD]\"";
        let command = dsg.run(&["/bin/sh", "-c", SAYS], "").output;
        let mut shell = dsg.open(&[], true);
        shell.types(&format!("{SAYS}\n"));
        // The first is what was typed.
        shell.until("$PWD]");
        shell.until("[");
        let rest = command.trim_end().trim_start_matches('[').to_owned();
        shell.until(&rest);
        shell.types("exit\n");
        wrong.is("the code of a shell", shell.code(), 0);
        wrong.is(
            "a home of the user's own",
            command.contains("/var/root root root /bin/zsh"),
            true,
        );
        dsg.ends();
    });
    // Another shell stays open beside each, so that they are one start of the kernel.
    let beside = dsg.open(&["/bin/cat"], false);
    let terminal = |work: &dyn Fn(&mut Shell)| dsg.terminal(work);
    wrong.part("a command beside an open shell", |wrong| {
        let began = Instant::now();
        let said = dsg.run(&["/bin/echo", "beside"], "").output;
        wrong.is("beside", said, "beside\n".to_owned());
        eprintln!(
            "a command beside an open shell took {} ms",
            began.elapsed().as_millis()
        );
    });
    wrong.part("the terminal's size", |_| {
        terminal(&|shell| {
            shell.types("stty size\n");
            shell.until("30 100");
            shell.input.resize(40, 120).unwrap();
            shell.types("stty size\n");
            shell.until("40 120");
        });
    });
    // What is typed for a program that reads it comes back twice: from the terminal, and from the program.
    stopping(&mut wrong, &dsg);
    wrong.part("what runs behind", |wrong| {
        let shell = terminal(&|shell| {
            shell.types("sleep 0.1 & wait; echo waited-$?\n");
            shell.until("waited-0");
            shell.types("exit 7\n");
        });
        wrong.is("exit 7", shell.code(), 7);
    });
    wrong.part("the commands of a Mac", |wrong| {
        const ASKS: &str = "for name in $(cat); do command -v $name > /dev/null || echo $name; done";
        // Of what macOS has in /bin, /sbin, /usr/bin and /usr/sbin, those that a shell's user calls by name.
        const WANTED: &str = "[ awk base64 basename bc cat chflags chgrp chmod chown chroot cksum clear \
            cmp column comm compress cp csplit curl cut date dd df diff dirname du echo ed egrep env \
            expand expr false fgrep file find fmt fold getconf getopt grep groups gunzip gzip head \
            hexdump hostname id ifconfig install jot kill killall last less link ln locale login \
            logname look ls make man md5 mkdir mkfifo mknod mktemp more mount mv nano nc nice nl nohup \
            nslookup od open paste patch pax perl pgrep ping pkill pr printenv printf ps pwd readlink \
            realpath reboot renice reset rev rm rmdir rsync scp script sed seq sh shasum shutdown sleep \
            sort split ssh stat strings stty su sudo sum sw_vers sync sysctl tail tar tee test time top \
            touch tput tr true tset tsort tty ul umount uname unexpand uniq unlink unvis unzip uptime \
            users uudecode uuencode vi view vim vis vm_stat w wc what whereis which who whoami whois \
            xargs xattr xxd yes zcat zip zsh";
        let missing = dsg.run(&["/bin/sh", "-c", ASKS], WANTED);
        wrong.is("asking for the commands", missing.code, 0);
        eprintln!(
            "not there of a Mac's commands: {}",
            missing.output.split_whitespace().collect::<Vec<_>>().join(" ")
        );
    });
    wrong.part("what the commands do", |wrong| {
        for (script, says) in [
            ("uname -m; uname -s", "x86_64\nDarwin\n"),
            ("printf 'b 2\\na 1\\n' | sort | awk '{ print $2 * 21 }'", "21\n42\n"),
            ("cd /tmp && echo packed > p && gzip p && file p.gz | cut -c1-26 && gunzip -c p.gz", "p.gz: gzip compressed data\npacked\n"),
            ("cd /tmp && echo 1 > a && echo 2 > b; diff a b; cmp a b", "1c1\n< 1\n---\n> 2\na b differ: char 1, line 1\n"),
            ("cd /tmp && diff -u a b > c; patch -s a < c && cat a", "2\n"),
            ("sleep 77 & pgrep -x sleep | wc -l | tr -d ' '; pkill -x sleep; wait $!; echo $?", "1\n143\n"),
            ("TERM=xterm-256color tput colors; install -m 600 /tmp/a /tmp/d && ls -l /tmp/d | cut -c1-10", "256\n-rw-------\n"),
            ("echo through | less", "through\n"),
            ("echo '2^70' | bc; cd /tmp && zip -q z.zip a && unzip -p z.zip a", "1180591620717411303424\n2\n"),
            ("cd /tmp && echo one > v && vim -es -c 's/one/two/' -c wq v; cat v; xxd -p v", "two\n74776f0a\n"),
            ("man ls | col -b | grep -c 'list directory contents'", "1\n"),
        ] {
            let said = dsg.run(&["/bin/sh", "-c", script], "");
            wrong.is(script, said.output.as_str(), says);
            if !said.errors.is_empty() {
                eprintln!("{script}: {}", said.errors);
            }
        }
    });
    // Last: every shell after it is the user's.
    wrong.part("the first user", |wrong| {
        let first = ["/usr/libexec/dsg-user", "--first"];
        wrong.is("nobody yet", dsg.run(&first, "").code, 1);
        let add = |name| ["/usr/libexec/dsg-user", "--add", name];
        wrong.is(
            "a name of the system's",
            dsg.run(&add("daemon"), "").code,
            3,
        );
        let mut shell = dsg.open(&add("ana"), true);
        shell.until("New password: ");
        shell.types("one\n");
        shell.until("again: ");
        shell.types("other\n");
        shell.until("New password: ");
        shell.types("correct horse\n");
        shell.until("again: ");
        shell.types("correct horse\n");
        wrong.is("making a user", shell.code(), 0);
        wrong.is("the user", dsg.run(&first, "").output, "ana\n".into());
        let said = dsg.run(
            &[
                "/bin/sh",
                "-c",
                "id -un; id -Gn; echo $HOME $PWD $SHELL; echo mine > own; ls -l own | cut -c1-10; \
               cat /etc/master.passwd",
            ],
            "",
        );
        let begins = "ana\nstaff admin\n/Users/ana /Users/ana /bin/zsh\n-rw-r--r--\n";
        wrong.is("what the user has", said.output.as_str(), begins);
        wrong.is(
            "the passwords are root's",
            said.errors.contains("ermission denied"),
            true,
        );
        wrong.is("a second user", dsg.run(&add("bo"), "").code != 0, true);
        let sudo = ["/usr/bin/sudo", "-S", "-p", "", "/usr/bin/id", "-un"];
        let done = dsg.run(&sudo, "correct horse\n");
        wrong.is("sudo", (done.output.as_str(), done.code), ("root\n", 0));
        // Without what it keeps of the password that was right just now.
        let _ = dsg.run(&["/usr/bin/sudo", "-K"], "");
        let refused = dsg.run(&sudo, "another\nwrong\none\n");
        wrong.is(
            "sudo with a wrong password",
            (refused.output.as_str(), refused.code),
            ("", 1),
        );
        let mut shell = dsg.open(&["/usr/bin/passwd"], true);
        for (asks, types) in [
            ("Old password: ", "correct horse\n"),
            ("New password: ", "battery staple\n"),
            ("again: ", "battery staple\n"),
        ] {
            shell.until(asks);
            shell.types(types);
        }
        wrong.is("another password", shell.code(), 0);
        let done = dsg.run(&sudo, "battery staple\n");
        wrong.is("sudo with that", done.output.as_str(), "root\n");
        let shell = terminal(&|shell| {
            shell.types("touch /dev/tty && echo tty-$?; tty | cut -c1-8\n");
            shell.until("tty-0");
            shell.until("/dev/tty");
            shell.types("exit\n");
        });
        wrong.is("a shell of the user's", shell.code(), 0);
    });
    drop(beside);
    dsg.ends();
    #[cfg(unix)]
    wrong.part("the host ends the service", |wrong| {
        let guests = || -> Vec<String> {
            let there = std::fs::read_dir(dsg.state.join("run")).unwrap();
            there
                .map(|file| file.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with(places::GUEST) && !name.ends_with(".listens"))
                .collect()
        };
        let mut shell = dsg.open(
            &[
                "/bin/sh",
                "-c",
                "echo late > ~/late; echo is-$((6 * 7)); cat",
            ],
            false,
        );
        shell.until("is-42");
        // The place has the number of the service's process in its name.
        let found = guests();
        wrong.is("the services", found.len(), 1);
        let service: i32 = found[0].rsplit('-').next().unwrap().parse().unwrap();
        // SAFETY: a plain signal, to the service that this test started.
        unsafe { libc::kill(service, libc::SIGTERM) };
        let ended = loop {
            match next(&mut shell.stream) {
                ShellReply::Output { .. } => {}
                ShellReply::Exited { error, .. } => break error,
            }
        };
        wrong.is(
            "what a shell hears",
            ended,
            Some("DSG shut down".to_owned()),
        );
        dsg.ends();
        // The kernel halted, and the service saw it.
        wrong.is("a failure", places::failed_log(&dsg.state).exists(), false);
        let log = std::fs::read_to_string(places::kernel_log(&dsg.state)).unwrap_or_default();
        wrong.is("the kernel's halt", log.contains("CPU halted"), true);
        wrong.is(
            "what was written",
            dsg.run(&["/bin/sh", "-c", "cat ~/late"], "").output,
            "late\n".into(),
        );
        dsg.ends();
    });

    drop(over);
    assert!(wrong.0.is_empty(), "{}", wrong.0.join("\n"));
    std::fs::remove_dir_all(&dsg.state).unwrap();
}
