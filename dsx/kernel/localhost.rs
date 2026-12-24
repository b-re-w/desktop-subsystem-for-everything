//! Servers of the guest at the localhost of its host.
//!
//! A program of the guest may listen for the guest alone, at 127.0.0.1 or ::1, as the servers of
//! developers' tools do. A subsystem whose programs are the user's own, as those of a Linux
//! distribution are, has the host's programs reach them there too ([`Localhost`]): the kernel then
//! says of such a place as well. The host has it at the same address, so nothing is open to the
//! network that the guest did not open.
//!
//! Where the guest's processes make their sockets themselves, one of those does that. Windows drops
//! what comes to a container from a program outside it over these addresses, and knows whose a
//! socket is by who made it. There a program outside ([`Outside`]) makes the socket and gives it to
//! the kernel's process, which takes who comes as from any other. It gives none that does not listen
//! yet: such a socket could still connect, to where the container's programs may not. One that
//! listens cannot. For a place at every address there is one at localhost beside it.
//!
//! This is for connections alone. A socket for datagrams that is made outside and handed in is heard
//! on as well, but Windows also takes what is sent over it to a program of the host, even once it was
//! shut for sending, and the container is there to keep the guest from those. So the guest is given
//! none: on Windows its servers of datagrams (UDP) are not reached at localhost.

use crate::listens::IN_USE;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

/// Makes sockets outside the guest's container. Each error is a number of the kernel's.
pub trait Outside: Send + Sync {
    /// Keeps `at` for the guest, where nobody comes yet, and returns a number for it. With `alone`
    /// the guest has the port at no other address, and `at` is another's as well when that one has
    /// the port at every address.
    fn hold(&self, at: SocketAddr, alone: bool) -> Result<u32, i32>;
    /// Has `held` listen, and gives it: a socket of this process's, which is the caller's to close.
    /// Nothing is held any more.
    fn listen(&self, held: u32) -> Result<usize, i32>;
    /// Holds it no more.
    fn let_go(&self, held: u32);
}

/// Has the host's programs reach the guest's servers at localhost.
#[derive(Clone)]
pub struct Localhost(Option<Arc<dyn Outside>>);

impl fmt::Debug for Localhost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Localhost")
    }
}

impl Localhost {
    /// With the sockets the guest's processes make.
    pub fn with_own() -> Self {
        Self(None)
    }

    /// With those that `outside` makes.
    pub fn with(outside: Arc<dyn Outside>) -> Self {
        Self(Some(outside))
    }

    /// Keeps the port of `at` at localhost, when `at` is every address: for each address there,
    /// what is held, or why it is not.
    pub(crate) fn hold(&self, at: SocketAddr, ipv6_alone: bool) -> Vec<Result<Held, NotHeld>> {
        let Some(outside) = self.0.as_ref().filter(|_| at.port() != 0) else {
            return Vec::new();
        };
        // One for IPv6 that is for IPv4 too has the sockets of those who come be for IPv6.
        let places: &[IpAddr] = match at.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => &[IpAddr::V4(Ipv4Addr::LOCALHOST)],
            IpAddr::V6(ip) if ip.is_unspecified() && ipv6_alone => {
                &[IpAddr::V6(Ipv6Addr::LOCALHOST)]
            }
            IpAddr::V6(ip) if ip.is_unspecified() => &[
                IpAddr::V6(Ipv6Addr::LOCALHOST),
                IpAddr::V6(Ipv4Addr::LOCALHOST.to_ipv6_mapped()),
            ],
            _ => &[],
        };
        (places.iter())
            .map(|ip| Held::new(outside, SocketAddr::new(*ip, at.port()), false))
            .collect()
    }

    /// A socket that listens at `at`, of localhost, and at no other address. `None` when the guest's
    /// process makes it.
    pub(crate) fn alone(&self, at: SocketAddr) -> Option<Result<usize, i32>> {
        let outside = self.0.as_ref()?;
        let held = Held::new(outside, at, true).map_err(|not| not.error);
        Some(held.and_then(|held| held.listen().map_err(|not| not.error)))
    }
}

/// An address that is not the guest's at localhost, and the kernel's error number that says why.
pub(crate) struct NotHeld {
    pub(crate) at: SocketAddr,
    pub(crate) error: i32,
}

impl NotHeld {
    /// Says so, once, where this process says what went wrong.
    pub(crate) fn say(&self) {
        let port = self.at.port();
        let ip = self.at.ip().to_canonical();
        match self.error {
            IN_USE => eprintln!(
                "localhost on port {port} is a program's of the host, which has {ip} there: \
                 the guest's server on that port is not reached at it"
            ),
            error => eprintln!(
                "the guest's server on port {port} is not reached at the host's {ip}: error {error}"
            ),
        }
    }
}

/// An address that is kept for the guest until this goes.
pub(crate) struct Held {
    outside: Arc<dyn Outside>,
    number: u32,
    pub(crate) at: SocketAddr,
    listens: bool,
}

impl Held {
    fn new(outside: &Arc<dyn Outside>, at: SocketAddr, alone: bool) -> Result<Self, NotHeld> {
        match outside.hold(at, alone) {
            Ok(number) => Ok(Self {
                outside: outside.clone(),
                number,
                at,
                listens: false,
            }),
            Err(error) => Err(NotHeld { at, error }),
        }
    }

    /// The socket that listens there from now on.
    pub(crate) fn listen(mut self) -> Result<usize, NotHeld> {
        let socket = self.outside.listen(self.number);
        self.listens = socket.is_ok();
        socket.map_err(|error| NotHeld { at: self.at, error })
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !self.listens {
            self.outside.let_go(self.number);
        }
    }
}
