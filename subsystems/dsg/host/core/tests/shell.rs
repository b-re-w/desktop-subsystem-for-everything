//! The whole of DSG, from a request for a shell to the guest's programs and back: the service, the kernel,
//! the guest's system and the user's disk.
//!
//! It needs an installation, whose folder DSG_TEST_PROGRAMS says, and the computer's hypervisor. Without
//! the first it says so and passes. The state is the test's own, apart from the user's.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dsg_host_core::{places, starting};
use dsx_files::lock::Lock;
use dsx_process::console::TerminalInput;
use dsx_process::shell_client::{ShellInput, ShellReply, ShellStream};
use dsx_process::terminal::ShellSpec;

/// Longer than all of it takes on a slow computer: what does not come by then does not come.
const AT_MOST: Duration = Duration::from_secs(120);

struct Shell {
    stream: ShellStream,
    input: ShellInput,
    said: String,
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
        }
    }

    /// Runs `command` with `input`, without a terminal.
    fn run(&self, command: &[&str], input: &str) -> Said {
        let mut shell = self.open(command, false);
        shell.input.write(input.as_bytes()).unwrap();
        shell.input.end().unwrap();
        let (mut output, mut errors) = (Vec::new(), Vec::new());
        loop {
            match shell.stream.reply().unwrap() {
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
            match self.stream.reply().unwrap() {
                ShellReply::Output { data, .. } => self.said += &String::from_utf8_lossy(&data),
                ended => panic!("{text:?} did not come before {ended:?}: {:?}", self.said),
            }
        }
    }

    fn code(mut self) -> i32 {
        loop {
            if let ShellReply::Exited { code, error } = self.stream.reply().unwrap() {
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
    Some(Dsg {
        programs: Path::new(&programs).to_owned(),
        state,
    })
}

/// Everything in one test: a computer may have room for one guest at a time.
#[test]
fn g_fr1_a_shell_of_the_guest_works_as_on_a_mac() {
    let Some(dsg) = dsg() else {
        return;
    };
    let (over, still) = std::sync::mpsc::channel::<()>();
    let state = dsg.state.clone();
    std::thread::spawn(move || {
        if still.recv_timeout(AT_MOST) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            eprintln!(
                "nothing came for {AT_MOST:?}; the kernel's log is in {}",
                state.display()
            );
            std::process::exit(101);
        }
    });

    // A command of its own: what it says, apart from its errors, and its code.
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
    assert_eq!(said, expected);
    dsg.ends();

    // What is written stays, also once the kernel ended.
    let wrote = dsg.run(&["/bin/sh", "-c", "cat > ~/kept; sync"], "a line\n");
    assert_eq!(wrote, Said::default());
    dsg.ends();
    assert_eq!(
        dsg.run(&["/bin/sh", "-c", "cat ~/kept"], "").output,
        "a line\n"
    );
    dsg.ends();

    // A terminal, with another one beside it.
    let mut shell = dsg.open(&[], true);
    shell.types("echo is-$((6 * 7))\n");
    shell.until("is-42");
    let began = Instant::now();
    assert_eq!(dsg.run(&["/bin/echo", "beside"], "").output, "beside\n");
    eprintln!(
        "a command beside an open shell took {} ms",
        began.elapsed().as_millis()
    );
    shell.types("stty size\n");
    shell.until("30 100");
    shell.input.resize(40, 120).unwrap();
    shell.types("stty size\n");
    shell.until("40 120");
    // What is typed for a program that reads it comes back twice: from the terminal, and from the program.
    shell.types("cat\n");
    shell.types("first\n");
    shell.until("first");
    shell.until("first");
    shell.types("\x03");
    shell.types("echo code-$?\n");
    shell.until("code-130");
    shell.types("cat\n");
    shell.types("second\n");
    shell.until("second");
    shell.until("second");
    shell.types("\x1a");
    shell.until("suspended");
    shell.types("fg\n");
    shell.until("continued");
    shell.types("third\n");
    shell.until("third");
    shell.until("third");
    // The end of what is typed.
    shell.types("\x04");
    shell.types("sleep 0.1 & wait; echo waited-$?\n");
    shell.until("waited-0");
    shell.types("exit 7\n");
    assert_eq!(shell.code(), 7);
    dsg.ends();

    drop(over);
    std::fs::remove_dir_all(&dsg.state).unwrap();
}
