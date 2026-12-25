//! The programs of the subsystems, which list their installed systems and change them.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};

/// A kind of system that DSX runs, any number of which may be installed. A kind that is added is
/// one more entry of [`KINDS`].
#[derive(Debug, PartialEq, Eq)]
pub struct Kind {
    pub tag: &'static str,
    pub program: &'static str,
}

pub static KINDS: [Kind; 1] = [Kind {
    tag: "dsl",
    program: "dsl",
}];

/// A subsystem's program, installed beside this app.
#[derive(Debug, Clone)]
pub struct Program {
    path: PathBuf,
    /// The folder of another state than the user's own.
    state: Option<String>,
}

impl Program {
    pub fn new(folder: &Path, kind: &Kind, state: Option<String>) -> Program {
        Program {
            path: folder.join(kind.program),
            state,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.path);
        if let Some(state) = &self.state {
            command.args(["--state", state]);
        }
        command
    }

    fn failed(&self, why: std::io::Error) -> String {
        format!("{}: {why}", self.path.display())
    }

    /// Has it do something, and gives what it printed once it did. An error is what it said.
    pub fn run(&self, words: &[String]) -> Result<String, String> {
        let output = self
            .command()
            .args(words)
            .stdin(Stdio::null())
            .output()
            .map_err(|why| self.failed(why))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }

    /// Hands `told` each line it prints of what it has, now and at each change, on a thread of its
    /// own, and `None` when it ended.
    pub fn follow(
        &self,
        told: impl Fn(Option<String>) + Send + 'static,
    ) -> Result<Following, String> {
        let mut child = self
            .command()
            .args(["settings", "--json", "--watch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|why| self.failed(why))?;
        let input = child.stdin.take();
        let output = child.stdout.take();
        std::thread::spawn(move || {
            let lines = output.map(|output| BufReader::new(output).lines());
            for line in lines.into_iter().flatten().map_while(Result::ok) {
                told(Some(line));
            }
            let _ = child.wait();
            told(None);
        });
        Ok(Following { _input: input })
    }
}

/// The program goes on until its input ends: when this is dropped, or this app is gone however
/// that ended.
pub struct Following {
    _input: Option<ChildStdin>,
}
