//! Programs of Windows that a distribution runs, on a host that has them: this program's part of
//! it (`guest/run/` is the rest).
//!
//! The host knows which distribution asks by a key, and only this program has the keys. So it
//! opens each connection itself, says the key on it and hands it to whoever asked at the
//! distribution's own socket. The distribution finds out no key, and has none to give away.

use std::fs::{self, File, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

use dsl_base_protocol::types::WindowsPrograms;
use dsl_run::handed;
use dsl_run_protocol::{from, send, LINK, PATHS, SOCKET};
use dsx_transport::host_link;
use dsx_transport::stream::{FramedConnection, StreamSocket};

use crate::sys;

/// The socket of a connection that somebody else goes on with: it stays open for them once this
/// program is done with it.
struct Kept(UnixStream);

impl Read for Kept {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl StreamSocket for Kept {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(timeout)
    }

    fn shutdown(&mut self) {}

    fn try_clone(&self) -> io::Result<Kept> {
        self.0.try_clone().map(Kept)
    }
}

/// What one distribution has for it.
pub struct Programs {
    asks: UnixListener,
    /// The folders of the host's `PATH` are written here. It is open from before the distribution
    /// ran, which could lead a path of its own to another distribution since.
    path: File,
    /// `None` until the host said it.
    key: Option<Vec<u8>>,
}

impl Programs {
    /// Makes it in the distribution whose files are at `root`, and which does not run yet. `None`
    /// on a host that has no programs for it.
    pub fn make(root: &Path) -> io::Result<Option<Programs>> {
        if !crate::parts::host_has_programs() {
            return Ok(None);
        }
        let at = |path: &str| root.join(path.trim_start_matches('/'));
        let asks = UnixListener::bind(at(SOCKET))?;
        asks.set_nonblocking(true)?;
        // Every user of the distribution runs them, as in WSL.
        fs::set_permissions(at(SOCKET), Permissions::from_mode(0o666))?;
        let path = File::create(at(PATHS))?;
        path.set_permissions(Permissions::from_mode(0o444))?;
        Ok(Some(Programs {
            asks,
            path,
            key: None,
        }))
    }

    /// Takes what the host said of this distribution.
    pub fn told(&mut self, said: &WindowsPrograms) {
        if let Err(error) = writeln!(self.path, "{}", said.path) {
            let id = &said.distribution;
            eprintln!("dsl-init: {id} does not have the host's PATH: {error}");
        }
        self.key = Some(said.key.clone());
    }

    /// What is waited for until a program asks. Who asks before the host said its key waits.
    pub fn fd(&self) -> libc::c_int {
        self.key.as_ref().map_or(-1, |_| self.asks.as_raw_fd())
    }

    /// Hands a connection to the program that asked. One that is told nothing gives up.
    pub fn answer(&self) -> io::Result<()> {
        let Some(key) = &self.key else {
            return Ok(());
        };
        let (to, _) = self.asks.accept()?;
        let link = host_link::link(LINK)?.ok_or(io::ErrorKind::NotFound)?;
        let mut says = FramedConnection::new(Kept(link.try_clone()?.into()));
        send(&mut says, from(key)).map_err(io::Error::other)?;
        handed::give(&to, link.as_fd())
    }
}

/// Has the kernel start `dsl-run` in place of programs of Windows, in every distribution.
pub fn register() {
    let formats = Path::new(dsl_run::FORMATS);
    let quiet = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
    let done = sys::mount("binfmt_misc", formats, "binfmt_misc", quiet, "")
        .and_then(|()| dsl_run::register(dsl_run::FIRST));
    if let Err(error) = done {
        eprintln!("dsl-init: no distribution runs programs of Windows: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsl_run_protocol::{decode, Body};

    #[test]
    fn l_fr18_a_connection_goes_on_after_the_key_was_said_on_it() {
        let (link, host) = UnixStream::pair().unwrap();
        let mut host = host_link::framed(host.into());
        let mut says = FramedConnection::new(Kept(link.try_clone().unwrap()));
        send(&mut says, from(b"key")).unwrap();
        drop(says);
        let Body::From(said) = decode(&host.recv(None).unwrap()).unwrap() else {
            panic!("another message");
        };
        assert_eq!(said.key, b"key");
        host_link::framed(link.into()).send(b"next").unwrap();
        assert_eq!(host.recv(None).unwrap(), b"next");
    }
}
