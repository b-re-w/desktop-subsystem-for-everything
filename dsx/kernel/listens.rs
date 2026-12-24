//! The places where a guest waits for connections from other computers and from programs of the
//! host.
//!
//! A program of the guest that takes an address for its socket takes it of the host too, so that
//! both agree on who has the port. When it listens, the host does, with the host process of that
//! program: to the host's firewall it is the program that others connect to. The host keeps who
//! comes, and gets each one a socket that was made for it before: the next one's, which a guest
//! process makes while it asks for the one that came.

use crate::links::{Shared, BROKEN, BYTES, ENDED};
use crate::localhost::{Held, Localhost, NotHeld};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

#[cfg(windows)]
#[path = "listens.mingw.rs"]
mod host;
#[cfg(unix)]
#[path = "listens.posix.rs"]
mod host;
#[cfg(not(any(windows, unix)))]
mod host {
    //! No guest process runs on these hosts yet, so there is no socket of one.
    use super::{Place, SocketAddr};
    use std::sync::Arc;

    pub(super) enum Socket {}

    impl Socket {
        pub(super) fn new(_: usize, _: SocketAddr, _: bool) -> Result<(Self, SocketAddr), i32> {
            Err(super::UNREACHABLE)
        }
        pub(super) fn alone(_: usize, _: SocketAddr) -> Result<(Self, SocketAddr), i32> {
            Err(super::UNREACHABLE)
        }
        pub(super) fn listening(_: usize) -> Result<(Self, SocketAddr), i32> {
            Err(super::UNREACHABLE)
        }
        pub(super) fn listen(&self, _: i32) -> Result<(), i32> {
            match *self {}
        }
        pub(super) fn wait(&self, _: &Arc<Place>, _: &Next) -> Result<(), i32> {
            match *self {}
        }
        pub(super) fn abandon(&self) {
            match *self {}
        }
        pub(super) fn close(&self) {
            match *self {}
        }
    }

    /// Nobody comes here, so nobody needs a socket made before.
    pub(super) const GIVEN: bool = false;

    pub(super) struct Next;

    impl Next {
        pub(super) fn new(_: Option<usize>, _: &Socket) -> Option<Self> {
            Some(Self)
        }
        pub(super) fn give(self) -> Option<usize> {
            None
        }
    }
}

/// The kernel's error number for a network that cannot be reached (`ENETUNREACH`).
#[cfg_attr(
    any(windows, unix),
    expect(dead_code, reason = "the host says why itself")
)]
const UNREACHABLE: i32 = 101;
/// The kernel's error number for what cannot be done without waiting (`EAGAIN`).
pub const AGAIN: i32 = 11;
/// The kernel's error number for who came and went before the guest asked (`ECONNABORTED`).
pub const WENT: i32 = 103;
/// The kernel's error number for a socket that is not there (`EBADF`).
const GONE: i32 = 9;
/// The kernel's error number for an address another has (`EADDRINUSE`).
pub(crate) const IN_USE: i32 = 98;

#[derive(Default)]
struct State {
    /// The socket for whoever comes next, or for who came.
    next: Option<host::Next>,
    /// The host tells of who comes next.
    waiting: bool,
    came: bool,
    /// Why nobody can come, as the kernel's error number, until the guest has heard of it. There
    /// is no `next` then.
    error: i32,
    over: bool,
    closed: bool,
}

impl State {
    /// The guest has something to ask for: who came, or why nobody can.
    fn has_news(&self) -> bool {
        self.came || self.error != 0
    }
}

/// One such place.
struct Place {
    number: u64,
    links: Weak<Shared>,
    socket: host::Socket,
    here: SocketAddr,
    /// Where others of the host come to beside it.
    localhost: Mutex<Beside>,
    state: Mutex<State>,
}

/// What a place at every address has at localhost, where a program outside the guest's container
/// makes it.
#[derive(Default)]
struct Beside {
    /// Kept until the place listens.
    held: Vec<Result<Held, NotHeld>>,
    /// Each with the number of the place it is beside.
    places: Vec<Arc<Place>>,
}

#[cfg_attr(
    not(any(windows, unix)),
    expect(dead_code, reason = "only a host with sockets says who came")
)]
impl Place {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|held| held.into_inner())
    }

    fn localhost(&self) -> MutexGuard<'_, Beside> {
        (self.localhost.lock()).unwrap_or_else(|held| held.into_inner())
    }

    /// A place of `socket`, which listens already.
    fn listening(number: u64, links: &Weak<Shared>, socket: usize) -> Result<Arc<Self>, i32> {
        let (socket, here) = host::Socket::listening(socket)?;
        Ok(Arc::new(Self {
            number,
            links: links.clone(),
            socket,
            here,
            localhost: Mutex::default(),
            state: Mutex::default(),
        }))
    }

    /// Whether it has the port and the address of `at`.
    fn has(&self, at: SocketAddr) -> bool {
        let same = |here: SocketAddr| {
            here.port() == at.port()
                && (here.ip().is_unspecified()
                    || here.ip().to_canonical() == at.ip().to_canonical())
        };
        same(self.here) || self.localhost().places.iter().any(|place| same(place.here))
    }

    /// This place, or the first beside it, that is as `which` says.
    fn find(self: &Arc<Self>, which: impl Fn(&State) -> bool) -> Option<Arc<Self>> {
        if which(&self.state()) {
            return Some(self.clone());
        }
        let beside = self.localhost();
        (beside.places.iter())
            .find(|place| which(&place.state()))
            .cloned()
    }

    /// Somebody came and has the socket, or it did not end well.
    fn came(&self, well: bool) {
        let mut state = self.state();
        state.waiting = false;
        state.came = well;
        if !well {
            state.error = WENT;
            state.next = None;
        }
        self.settle(state);
    }

    fn settle(&self, mut state: MutexGuard<'_, State>) {
        if !state.over {
            let news = state.has_news();
            drop(state);
            if let Some(links) = self.links.upgrade().filter(|_| news) {
                links.tell(self.number);
            }
        } else if !state.waiting && !state.closed {
            state.closed = true;
            state.next = None;
            self.socket.close();
        }
    }

    fn end(&self) {
        let mut state = self.state();
        state.over = true;
        self.socket.abandon();
        self.settle(state);
        let beside = std::mem::take(&mut *self.localhost());
        for place in beside.places {
            place.end();
        }
    }
}

/// The places of one kernel.
#[derive(Default)]
pub(crate) struct Listens {
    /// Has the host's programs reach what listens at localhost, when they are to.
    localhost: Option<Localhost>,
    places: Mutex<BTreeMap<u64, Arc<Place>>>,
}

impl Listens {
    fn places(&self) -> MutexGuard<'_, BTreeMap<u64, Arc<Place>>> {
        self.places.lock().unwrap_or_else(|held| held.into_inner())
    }

    fn place(&self, number: u64) -> Option<Arc<Place>> {
        self.places().get(&number).cloned()
    }

    pub(crate) fn at_localhost(&mut self, localhost: Option<Localhost>) {
        self.localhost = localhost;
    }

    /// Says that the place `number`, 0 for none, is not reached there, unless what has the address
    /// is another place of the guest's.
    fn say_why(&self, number: u64, not: &NotHeld) {
        let own = |place: &Arc<Place>| place.number != number && place.has(not.at);
        if not.error != IN_USE || !self.places().values().any(own) {
            not.say();
        }
    }

    /// A place at `at` that listens already, when `at` is of localhost and a program outside the
    /// guest's container makes its socket. `None` when the guest's process makes one for
    /// [`Self::bind`].
    pub(crate) fn alone(&self, links: &Arc<Shared>, at: SocketAddr) -> Option<Result<u64, i32>> {
        let localhost = (self.localhost.as_ref()).filter(|_| at.ip().is_loopback())?;
        let place = localhost
            .alone(at)?
            .and_then(|socket| Place::listening(links.number(), &Arc::downgrade(links), socket));
        Some(match place {
            Ok(place) => {
                let number = place.number;
                self.places().insert(number, place);
                Ok(number)
            }
            Err(error) => {
                self.say_why(0, &NotHeld { at, error });
                Err(error)
            }
        })
    }

    pub(crate) fn bind(
        &self,
        links: &Arc<Shared>,
        socket: usize,
        at: SocketAddr,
        ipv6_alone: bool,
    ) -> Result<u64, i32> {
        // Before the place itself: another user's program has no address of a port whose every
        // address is taken already.
        let held = (self.localhost.as_ref())
            .map(|localhost| localhost.hold(at, ipv6_alone))
            .unwrap_or_default();
        let (socket, here) = if self.localhost.is_some() && at.ip().is_loopback() {
            host::Socket::alone(socket, at)
                .inspect_err(|&error| self.say_why(0, &NotHeld { at, error }))?
        } else {
            host::Socket::new(socket, at, ipv6_alone)?
        };
        let place = Arc::new(Place {
            number: links.number(),
            links: Arc::downgrade(links),
            socket,
            here,
            localhost: Mutex::new(Beside {
                held,
                places: Vec::new(),
            }),
            state: Mutex::new(State {
                next: None,
                waiting: false,
                came: false,
                error: 0,
                over: false,
                closed: false,
            }),
        });
        self.places().insert(place.number, place.clone());
        Ok(place.number)
    }

    /// Whether sockets of the place are for IPv6. `None` when there is no such place.
    pub(crate) fn ipv6(&self, number: u64) -> Option<bool> {
        Some(self.place(number)?.here.is_ipv6())
    }

    pub(crate) fn listen(&self, number: u64, backlog: i32) -> Result<(), i32> {
        let place = self.place(number).ok_or(GONE)?;
        place.socket.listen(backlog).inspect_err(|&error| {
            if self.localhost.is_some() && place.here.ip().is_loopback() {
                let at = place.here;
                self.say_why(number, &NotHeld { at, error });
            }
        })?;
        let held = std::mem::take(&mut place.localhost().held);
        for held in held {
            let beside = held.and_then(|held| {
                let at = held.at;
                Place::listening(number, &place.links, held.listen()?)
                    .map_err(|error| NotHeld { at, error })
            });
            match beside {
                Ok(beside) => place.localhost().places.push(beside),
                Err(not) => self.say_why(number, &not),
            }
        }
        Ok(())
    }

    /// Whether the place takes one more socket for who comes next ([`Self::provide`]): a place at
    /// every address may have others beside it, and each takes one.
    pub(crate) fn wants(&self, number: u64) -> bool {
        let wants = |state: &State| state.next.is_none() && state.error == 0 && !state.over;
        (self.place(number)).is_some_and(|place| place.find(wants).is_some())
    }

    /// Whether whoever comes gets a socket that a guest process made before ([`Self::provide`]).
    /// A host that makes the socket of who came itself takes none.
    pub(crate) fn given() -> bool {
        host::GIVEN
    }

    /// Whoever comes next gets `socket`, which is this function's to close, or one the host makes
    /// then when it takes none ([`Self::given`]). What is wrong is told when the guest asks who
    /// came, too.
    pub(crate) fn provide(&self, number: u64, socket: Option<usize>) -> Result<(), i32> {
        let place = self.place(number).ok_or(GONE)?;
        let place = (place.find(|state| state.next.is_none())).unwrap_or(place);
        let next = host::Next::new(socket, &place.socket).ok_or(GONE)?;
        let mut state = place.state();
        if state.next.is_some() || state.over {
            return Ok(());
        }
        match place.socket.wait(&place, &next) {
            Ok(()) => {
                state.waiting = true;
                state.next = Some(next);
                Ok(())
            }
            Err(error) => {
                state.error = error;
                place.settle(state);
                Err(error)
            }
        }
    }

    /// The socket of who came, which is the caller's to close.
    pub(crate) fn take(&self, number: u64) -> Result<usize, i32> {
        let place = self.place(number).ok_or(GONE)?;
        let place = place.find(State::has_news).unwrap_or(place);
        let mut state = place.state();
        if state.error != 0 {
            return Err(std::mem::take(&mut state.error));
        }
        if !std::mem::take(&mut state.came) {
            return Err(AGAIN);
        }
        state.next.take().and_then(host::Next::give).ok_or(AGAIN)
    }

    pub(crate) fn here(&self, number: u64) -> Option<SocketAddr> {
        Some(self.place(number)?.here)
    }

    pub(crate) fn state(&self, number: u64) -> u64 {
        match self.place(number) {
            None => ENDED | BROKEN,
            Some(place) if place.find(State::has_news).is_some() => BYTES,
            Some(_) => 0,
        }
    }

    pub(crate) fn close(&self, number: u64) {
        let place = self.places().remove(&number);
        if let Some(place) = place {
            place.end();
        }
    }
}

impl Drop for Listens {
    fn drop(&mut self) {
        let places = std::mem::take(&mut *self.places());
        for place in places.into_values() {
            place.end();
        }
    }
}
