//! Programs of Windows that a distribution runs, on a host that has them: this program's part of
//! it (`guest/run/` is the rest).
//!
//! The host knows which distribution asks by a key, and only this program has the keys. So it
//! opens each connection itself, says the key on it and hands it to whoever asked at the
//! distribution's own socket. The distribution finds out no key, and has none to give away.

use std::fs::{self, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

use dsl_base_protocol::types::{Settings, WindowsPrograms};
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
    key: Vec<u8>,
}

impl Programs {
    /// Makes it in the distribution whose files are at `root`, and which does not run yet, of what
    /// the host said of it. `settings` are those it runs with.
    pub fn make(root: &Path, said: &WindowsPrograms, settings: &Settings) -> io::Result<Programs> {
        let at = |path: &str| root.join(path.trim_start_matches('/'));
        let asks = UnixListener::bind(at(SOCKET))?;
        asks.set_nonblocking(true)?;
        // Every user of the distribution runs them, as in WSL.
        fs::set_permissions(at(SOCKET), Permissions::from_mode(0o666))?;
        let path = match settings.windows_path {
            Some(true) => said.path.as_str(),
            _ => "",
        };
        fs::write(at(PATHS), format!("{path}\n"))?;
        fs::set_permissions(at(PATHS), Permissions::from_mode(0o444))?;
        Ok(Programs {
            asks,
            key: said.key.clone(),
        })
    }

    /// What is waited for until a program asks.
    pub fn fd(&self) -> libc::c_int {
        self.asks.as_raw_fd()
    }

    /// Hands a connection to the program that asked. One that is told nothing gives up.
    pub fn answer(&self) -> io::Result<()> {
        let (to, _) = self.asks.accept()?;
        let link = host_link::link(LINK)?.ok_or(io::ErrorKind::NotFound)?;
        let mut says = FramedConnection::new(Kept(link.try_clone()?.into()));
        send(&mut says, from(&self.key)).map_err(io::Error::other)?;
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
    #[test]
    fn l_fr18_a_distribution_has_the_hosts_path_unless_that_is_turned_off() {
        let root = std::env::temp_dir().join(format!("dsl-programs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let said = WindowsPrograms {
            key: b"key".to_vec(),
            path: "/mnt/c/a:/mnt/c/b".into(),
        };
        for (on, path) in [(true, "/mnt/c/a:/mnt/c/b\n"), (false, "\n")] {
            fs::create_dir_all(root.join("run/dsl")).unwrap();
            let settings = Settings {
                windows_path: Some(on),
                ..Settings::default()
            };
            let programs = Programs::make(&root, &said, &settings).unwrap();
            assert!(programs.fd() >= 0);
            let at = root.join(PATHS.trim_start_matches('/'));
            assert_eq!(fs::read_to_string(at).unwrap(), path);
            fs::remove_dir_all(&root).unwrap();
        }
    }
}
