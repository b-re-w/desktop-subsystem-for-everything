//! Connections to the web that one question after the other goes over, for who has many in a row.
//!
//! A program of its own for each question, as a run of `curl` is, connects anew each time: its start, the name, the
//! connection and the exchange of keys come before the question. Here the host's own library does what that program
//! does, and keeps the connection until it is told that nobody asks for a while ([`Connections::rest`]):
//!
//! - Linux and macOS: libcurl, which `curl` itself is made of. It is asked for as `curl` would be, so a proxy, its
//!   sign-in and the environment count alike.
//! - Windows has no libcurl. Its own programs use WinHTTP, which checks a server by the same store. It is asked only
//!   where nothing or a plain proxy is on the way.
//!
//! What this gives is what `curl --include` writes, so who reads the one can read the other. Where the host's library
//! is not there, or a question is not for it, nothing is given and `curl` is to be run.

use std::io::Read;
use std::time::Duration;

use dsx_proxy::Way;

#[cfg_attr(windows, path = "web_connections.mingw.rs")]
#[cfg_attr(unix, path = "web_connections.posix.rs")]
#[cfg(any(windows, unix))]
mod host;

/// What to ask a server for.
#[derive(Debug, Clone)]
pub struct Question {
    pub url: String,
    pub agent: String,
    /// Which bytes, as `0-9,20-29`.
    pub range: String,
    /// How long it may take to reach the server, and how long that may send nothing.
    pub connect: Duration,
    pub silence: Duration,
    /// What the host says is on the way. `None` has the proxy of the environment count.
    pub way: Option<Way>,
}

/// Why an answer ended early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    /// Without the address, which may be one that nobody else is to see. Who asked knows it.
    pub why: String,
    /// The number that `curl` ends with for it.
    pub code: i32,
}

/// The answers to some questions: the head and the body of each, one after the other. It ends early with the first
/// that fails.
pub trait Answers: Read + Send {
    /// Goes on to the end of all of them, and says whether one failed. A connection is free for the next question
    /// only then.
    fn end(&mut self) -> Result<(), Stopped>;
}

/// Connections that are kept from one question to the next.
#[derive(Default)]
pub struct Connections {
    #[cfg(any(windows, unix))]
    host: host::Connections,
}

impl Connections {
    /// Asks `questions` one after the other. `None` when the host's library is not for them.
    pub fn ask(&self, questions: Vec<Question>) -> Option<Box<dyn Answers>> {
        #[cfg(any(windows, unix))]
        return self.host.ask(questions);
        #[cfg(not(any(windows, unix)))]
        {
            drop(questions);
            None
        }
    }

    /// Nobody asks for a while: the connections that nobody uses now end.
    pub fn rest(&self) {
        #[cfg(any(windows, unix))]
        self.host.rest();
    }
}
