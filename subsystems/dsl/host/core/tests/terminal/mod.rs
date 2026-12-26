//! A terminal window for a test: a program runs in it, the test types, reads the screen's bytes
//! and changes the window's size.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

#[cfg(windows)]
#[path = "terminal.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "terminal.native.rs"]
mod host;

pub struct Terminal {
    host: host::Host,
    keys: File,
    shown: Receiver<Vec<u8>>,
    text: String,
}

impl Terminal {
    pub fn start(program: &Path, arguments: &[&str], (rows, cols): (u16, u16)) -> Terminal {
        let (host, keys, mut screen) = host::start(program, arguments, rows, cols);
        let (shows, shown) = channel();
        std::thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(count @ 1..) = screen.read(&mut bytes) {
                let _ = shows.send(bytes[..count].to_vec());
            }
        });
        Terminal {
            host,
            keys,
            shown,
            text: String::new(),
        }
    }

    pub fn type_in(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.host.resize(rows, cols);
    }

    /// Reads until the screen was given `text`, and fails when that takes longer than `within`.
    /// Gives what came before it.
    pub fn until(&mut self, text: &str, within: Duration) -> String {
        let end = Instant::now() + within;
        while !self.text.contains(text) {
            let left = end.saturating_duration_since(Instant::now());
            match self.shown.recv_timeout(left) {
                Ok(more) => self.text += &String::from_utf8_lossy(&more),
                Err(why) => panic!("no {text:?} on the screen ({why}): {:?}", self.text),
            }
        }
        let at = self.text.find(text).unwrap();
        println!("{}", &self.text[..at + text.len()]);
        let before = self.text[..at].to_owned();
        self.text.drain(..at + text.len());
        before
    }

    /// The program's exit code, once it ended.
    pub fn end(self) -> i32 {
        self.host.end()
    }
}
