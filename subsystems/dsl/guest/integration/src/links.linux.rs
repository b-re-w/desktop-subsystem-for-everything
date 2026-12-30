//! Opens a link for a program of a distribution: with the distribution's own browser
//! ([`crate::browser`]), or with the host's.
//!
//! The host is asked through a socket that the guest's first program listens on. It is one more thing that a
//! thread which is there anyway sleeps on, so nothing runs for it before a link is opened.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use dsx_base::web_link;

use crate::browser::{own, DOOR, XDG_OPEN};
use crate::exec::Target;
use crate::root::Root;

/// The most programs of one distribution that wait to be heard at once. The others wait until one leaves.
pub const AT_ONCE: usize = 16;

/// An answer begins with one of these, and the reason follows the second.
const OPENED: u8 = 0;
const FAILED: u8 = 1;

/// The most of an answer that is read.
const ANSWER: usize = 4096;

/// A socket whose messages stay whole, as nobody waits for the rest of one here.
fn socket(flags: libc::c_int) -> io::Result<OwnedFd> {
    let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC | flags;
    // SAFETY: no pointers; the descriptor is this caller's alone.
    let made = unsafe { libc::socket(libc::AF_UNIX, kind, 0) };
    if made < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just made, and nobody else's.
    Ok(unsafe { OwnedFd::from_raw_fd(made) })
}

fn address(path: &Path) -> io::Result<(libc::sockaddr_un, libc::socklen_t)> {
    // SAFETY: zeroes are an address without a path.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= address.sun_path.len() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for (to, from) in address.sun_path.iter_mut().zip(bytes) {
        *to = *from as libc::c_char;
    }
    Ok((address, size_of::<libc::sockaddr_un>() as libc::socklen_t))
}

fn done(result: libc::c_int) -> io::Result<()> {
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Where the programs of one distribution ask.
#[derive(Debug)]
pub struct Door(OwnedFd);

impl Door {
    /// Listens at `path`, where any user of the distribution may ask.
    pub fn make(path: &Path) -> io::Result<Door> {
        let listener = socket(libc::SOCK_NONBLOCK)?;
        let (address, size) = address(path)?;
        // SAFETY: an address of this size, which lives through the call.
        done(unsafe { libc::bind(listener.as_raw_fd(), (&raw const address).cast(), size) })?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))?;
        // SAFETY: no pointers.
        done(unsafe { libc::listen(listener.as_raw_fd(), AT_ONCE as libc::c_int) })?;
        Ok(Door(listener))
    }

    /// Can be read while somebody waits to be let in.
    pub fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    /// A program that came, if there is one.
    pub fn next(&self) -> Option<Asking> {
        let flags = libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        let nobody = std::ptr::null_mut();
        // SAFETY: nothing is written about who came.
        let came = unsafe { libc::accept4(self.fd(), nobody, std::ptr::null_mut(), flags) };
        // SAFETY: just made, and nobody else's.
        (came >= 0).then(|| Asking(unsafe { OwnedFd::from_raw_fd(came) }.into()))
    }
}

/// A program that has a link opened, and waits to hear how that went. It hears that the host is gone when
/// this is dropped.
#[derive(Debug)]
pub struct Asking(UnixStream);

impl Asking {
    pub fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }

    /// The link, once [`Asking::fd`] can be read. `None` when it left.
    pub fn link(&mut self) -> Option<Result<String, String>> {
        let mut bytes = vec![0; web_link::MAX_BYTES + 1];
        let length = self.0.read(&mut bytes).ok().filter(|length| *length > 0)?;
        let text = std::str::from_utf8(&bytes[..length]);
        Some(match text.map(web_link::checked) {
            Ok(link) => link.map(str::to_owned),
            Err(_) => Err("the link is no text".into()),
        })
    }

    /// Says how it went; an empty `error` is that it was opened. One that left hears nothing.
    pub fn answer(mut self, error: &str) {
        let mut answer = vec![if error.is_empty() { OPENED } else { FAILED }];
        answer.extend(error.bytes().take(ANSWER - 1));
        let _ = self.0.write(&answer);
    }
}

/// Has the host open `url`.
fn ask(door: &Path, url: &str) -> Result<(), String> {
    let failed = |why: io::Error| format!("the host cannot be asked: {why}");
    let host = socket(0).map_err(failed)?;
    let (address, size) = address(door).map_err(failed)?;
    // SAFETY: an address of this size, which lives through the call.
    done(unsafe { libc::connect(host.as_raw_fd(), (&raw const address).cast(), size) })
        .map_err(failed)?;
    let mut host = UnixStream::from(host);
    host.write_all(url.as_bytes()).map_err(failed)?;
    let mut answer = [0; ANSWER];
    let length = host.read(&mut answer).map_err(failed)?;
    match &answer[..length] {
        [] => Err("the host is gone".into()),
        [OPENED, ..] => Ok(()),
        [_, why @ ..] => Err(String::from_utf8_lossy(why).into_owned()),
    }
}

/// What this program does by the name `name`: opens the one thing it is given. It becomes the
/// distribution's browser where there is one.
pub fn main(name: &str, words: &[OsString]) -> Result<(), String> {
    let [word] = words else {
        return Err(format!("usage: {name} <link>"));
    };
    let word = word.to_str().ok_or("the link is no text")?;
    let web = web_link::checked(word);
    if name == XDG_OPEN && web.is_err() {
        return Err(format!(
            "{word:?} is no web link; the package xdg-utils opens files and other links"
        ));
    }
    let word = web.as_ref().map_or(word, |link| *link);
    let target = Target::parse(word).ok_or_else(|| format!("{word:?} is no path and no link"))?;
    let set = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|value| value.starts_with('/'))
    };
    let home = set("HOME").unwrap_or_else(|| "/root".into());
    let config = set("XDG_CONFIG_HOME").unwrap_or_else(|| format!("{home}/.config"));
    let tree = Root::open(Path::new("/")).map_err(|why| why.to_string())?;
    if let Some(line) = own(&tree, &home, &config, &target) {
        // Debian's own chooser goes by this variable, which would lead back here.
        let why = Command::new(&line[0])
            .args(&line[1..])
            .env_remove("BROWSER")
            .exec();
        return Err(format!("{} does not start: {why}", line[0]));
    }
    ask(Path::new(DOOR), web?)
}

/// The name this program was started by, when that is one of a browser's.
pub fn name(started_as: Option<&OsStr>) -> Option<&'static str> {
    let name = Path::new(started_as?).file_name()?;
    [crate::browser::NAME, XDG_OPEN]
        .into_iter()
        .find(|one| name == *one)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr24_a_program_hears_how_its_link_was_opened() {
        let place = std::env::temp_dir().join(format!("dsl-links-{}", std::process::id()));
        let _ = std::fs::remove_file(&place);
        let door = Door::make(&place).unwrap();
        assert!(door.next().is_none());
        let asks = |url: &'static str, heard: Option<&str>| {
            let from = place.clone();
            let asking = std::thread::spawn(move || ask(&from, url));
            let wait = |fd| {
                let mut wait = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one structure, which lives through the call.
                assert_eq!(unsafe { libc::poll(&mut wait, 1, 10_000) }, 1);
            };
            wait(door.fd());
            let mut program = door.next().unwrap();
            wait(program.fd());
            let link = program.link().unwrap();
            match (&link, heard) {
                (Ok(_), Some(error)) => program.answer(error),
                (Err(why), _) => program.answer(why),
                (Ok(_), None) => drop(program),
            }
            (link, asking.join().unwrap())
        };
        let (link, told) = asks("https://example.com/", Some(""));
        assert_eq!(
            (link.unwrap().as_str(), told),
            ("https://example.com/", Ok(()))
        );
        let (_, told) = asks("https://example.com/", Some("no browser"));
        assert_eq!(told, Err("no browser".into()));
        // The host went away meanwhile.
        assert!(asks("https://example.com/", None).1.is_err());
        // A program that asks past the check is refused here too.
        let (link, told) = asks("file:///etc/passwd", Some(""));
        assert!(link.is_err() && told.is_err());
        std::fs::remove_file(&place).unwrap();
    }

    #[test]
    fn l_fr24_the_program_goes_by_the_name_it_is_started_by() {
        let name = |path: &str| name(Some(OsStr::new(path)));
        assert_eq!(name("/run/dsl/browser"), Some("browser"));
        assert_eq!(name("xdg-open"), Some("xdg-open"));
        assert_eq!(name(crate::units::PROGRAM), None);
    }

    #[test]
    fn l_fr24_xdg_open_opens_no_file_on_the_host() {
        for word in ["file:///etc/passwd", "/etc/passwd", "ms-settings:", "a.txt"] {
            assert!(main(XDG_OPEN, &[word.into()]).is_err(), "{word}");
        }
    }
}
