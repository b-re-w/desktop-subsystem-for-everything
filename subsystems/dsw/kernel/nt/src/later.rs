//! What the driver of the disk asks for and does not wait for: the guest goes on, several requests are seen to at once, and
//! an interrupt says that some are done.
//!
//! The disk's driver has no device that Windows would give an interrupt. It hears the one of the messages for programs
//! ([`crate::link`]), which the input's driver passes on. So there is none before that driver is there, nor after it went:
//! whoever asks meanwhile waits for the answer, as with the other requests of the disk ([`crate::disk`]). Who is to wait is
//! decided here alone, by whether the guest lets that interrupt come ([`Later::is_heard`]).

use crate::disk::{Counts, Disk};
use crate::input::Raises;
use dsx_memory::{Pool, PAGE};
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How many requests are seen to at once, each by a thread that sleeps while there is none.
pub const WORKERS: usize = 4;
/// How many may be there that are not done. Whoever asks for more waits.
const MOST: usize = 256;
/// How much is copied in one go.
const PART: usize = 64 << 10;

/// A request, with the places in the guest's memory that it is about, in their order.
pub(crate) struct Request {
    pub is_write: bool,
    pub at: u64,
    pub len: u64,
    pub places: Vec<(u64, usize)>,
    /// What the driver knows it by.
    pub tag: u64,
}

#[derive(Default)]
struct Held {
    is_heard: bool,
    is_over: bool,
    waiting: VecDeque<Request>,
    /// Those that wait and those that are seen to.
    under_way: usize,
    /// Those that are done, and whether each was.
    done: VecDeque<(u64, bool)>,
    /// The guest was told that there are some, and has not asked for all of them yet.
    is_told: bool,
    counts: Counts,
    wrong: Vec<String>,
    /// When the interrupt was first let in, from the beginning on.
    heard_after: Option<Duration>,
}

pub struct Later<'a> {
    disk: &'a dyn Disk,
    memory: &'a Pool,
    raises: Mutex<Raises>,
    held: Mutex<Held>,
    comes: Condvar,
    is_idle: Condvar,
    begun: Instant,
}

impl<'a> Later<'a> {
    pub fn new(disk: &'a dyn Disk, memory: &'a Pool, raises: Raises) -> Later<'a> {
        Later {
            disk,
            memory,
            raises: Mutex::new(raises),
            held: Mutex::default(),
            comes: Condvar::new(),
            is_idle: Condvar::new(),
            begun: Instant::now(),
        }
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn until_idle<'h>(&self, mut held: MutexGuard<'h, Held>) -> MutexGuard<'h, Held> {
        while held.under_way != 0 && !held.is_over {
            held = (self.is_idle.wait(held)).unwrap_or_else(PoisonError::into_inner);
        }
        held
    }

    /// Whether the guest lets the interrupt come from here on. This is called before it stops to, and comes back once all
    /// that was asked for is done: nobody would tell of it later.
    pub fn is_heard(&self, is: bool) {
        let mut held = self.held();
        held.is_heard = is;
        if is {
            held.heard_after.get_or_insert(self.begun.elapsed());
        }
        if !is {
            drop(self.until_idle(held));
        }
    }

    /// Waits until all that was asked for is done.
    pub(crate) fn all(&self) {
        drop(self.until_idle(self.held()));
    }

    /// Takes `request`, which is done later. It comes back where the guest is to wait for it.
    pub(crate) fn takes(&self, request: Request) -> Result<(), Request> {
        let mut held = self.held();
        if !held.is_heard || held.is_over || held.under_way == MOST {
            return Err(request);
        }
        held.under_way += 1;
        held.counts.later += 1;
        held.counts.at_once = held.counts.at_once.max(held.under_way as u64);
        held.waiting.push_back(request);
        drop(held);
        self.comes.notify_one();
        Ok(())
    }

    /// The next ones that are done, as many as there is `room` for: what the driver knows each by, and whether it was.
    pub(crate) fn done(&self, room: usize) -> Vec<(u64, bool)> {
        let mut held = self.held();
        let count = held.done.len().min(room);
        // With fewer than it had room for, it hears of the next one.
        held.is_told = count == room;
        held.done.drain(..count).collect()
    }

    /// Sees to requests until the run is over.
    pub fn works(&self) {
        let mut part = Vec::new();
        let mut held = self.held();
        loop {
            if held.is_over {
                return;
            }
            let Some(request) = held.waiting.pop_front() else {
                held = (self.comes.wait(held)).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            drop(held);
            // It is there while there is something to do, and no longer.
            let done = self.does(&request, &mut part);
            held = self.held();
            if held.waiting.is_empty() {
                part = Vec::new();
            }
            let (kind, len) = (request.is_write, request.len);
            held.counts.note(request.at, len, kind);
            held.done.push_back((request.tag, done.is_ok()));
            held.wrong.extend(done.err());
            held.under_way -= 1;
            if !std::mem::replace(&mut held.is_told, true) {
                if let Err(why) = (self.raises.lock().unwrap_or_else(PoisonError::into_inner))() {
                    held.wrong.push(format!("the disk's interrupt: {why}"));
                }
            }
            if held.under_way == 0 {
                self.is_idle.notify_all();
            }
        }
    }

    fn does(&self, request: &Request, part: &mut Vec<u8>) -> Result<(), String> {
        part.resize(PART.min(request.len as usize), 0);
        let failed = |what: &str, why: std::io::Error| {
            let verb = if request.is_write {
                "writing to"
            } else {
                "reading"
            };
            format!("{verb} the disk at {:#x}: {what}{why}", request.at)
        };
        let of_memory = |why| failed("the guest's memory: ", why);
        let mut places = request.places.iter().copied();
        let mut now = places.next();
        let mut from = 0;
        while from < request.len {
            let len = (request.len - from).min(PART as u64) as usize;
            let part = &mut part[..len];
            if !request.is_write {
                (self.disk.read(request.at + from, part)).map_err(|why| failed("", why))?;
            }
            let mut done = 0;
            while done < len {
                let Some((place, left)) = now.filter(|(_, left)| *left != 0) else {
                    now = places.next();
                    if now.is_none() {
                        return Err("a request of the disk has less memory than it says".to_owned());
                    }
                    continue;
                };
                let some = left.min(len - done);
                let bytes = &mut part[done..done + some];
                (self.memory.commit(place, some as u64)).map_err(of_memory)?;
                match request.is_write {
                    true => self.memory.read(place, bytes),
                    false => self.memory.write(place, bytes),
                }
                .map_err(of_memory)?;
                now = Some((place + some as u64, left - some));
                done += some;
            }
            if request.is_write {
                (self.disk.write(request.at + from, part)).map_err(|why| failed("", why))?;
            }
            from += len as u64;
        }
        Ok(())
    }

    /// The run is over: nobody waits for anything any more.
    pub fn over(&self) {
        self.held().is_over = true;
        self.comes.notify_all();
        self.is_idle.notify_all();
    }

    /// How long after the beginning the guest first let the interrupt come. Until then it waited for every request.
    pub fn heard_after(&self) -> Option<Duration> {
        self.held().heard_after
    }

    /// What was done so, and what went wrong with it.
    pub(crate) fn told(&self) -> (Counts, Vec<String>) {
        let held = self.held();
        (held.counts.clone(), held.wrong.clone())
    }
}

/// Where the `len` bytes at `address` are in `memory` for a processor with the tables at `top`. `None` where some are
/// nowhere. They are looked for while the guest waits: its tables may be others later.
pub(crate) fn places(memory: &Pool, top: u64, address: u64, len: u64) -> Option<Vec<(u64, usize)>> {
    let mut places: Vec<(u64, usize)> = Vec::new();
    let mut done = 0;
    while done < len {
        let now = address.checked_add(done)?;
        let some = (PAGE - now % PAGE).min(len - done);
        let at = crate::space::leads_from(memory, top, now)?;
        if at.checked_add(some)? > memory.len() {
            return None;
        }
        match places.last_mut() {
            // Right behind the one before.
            Some((place, held)) if *place + *held as u64 == at => *held += some as usize,
            _ => places.push((at, some as usize)),
        }
        done += some;
    }
    Some(places)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::testing::Counted;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Barrier};

    /// Ends the threads also where a test does not come to its end.
    struct Over<'l, 'a>(&'l Later<'a>);

    impl Drop for Over<'_, '_> {
        fn drop(&mut self) {
            self.0.over();
        }
    }

    fn request(tag: u64, at: u64, places: Vec<(u64, usize)>) -> Request {
        let len = places.iter().map(|(_, len)| *len as u64).sum();
        Request {
            is_write: false,
            at,
            len,
            places,
            tag,
        }
    }

    #[test]
    fn w_fr8_what_the_guest_does_not_wait_for_is_done_and_told_once() {
        let memory = Pool::create(1 << 20).unwrap();
        let disk = Counted::new(1 << 20);
        let raised = Arc::new(AtomicU32::new(0));
        let raises = Arc::clone(&raised);
        let later = Later::new(
            &disk,
            &memory,
            Box::new(move || {
                raises.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        );
        // Nobody hears an interrupt yet, so whoever asks waits.
        assert!(later.takes(request(1, 0, vec![(0, 512)])).is_err());
        later.is_heard(true);
        std::thread::scope(|threads| {
            let _over = Over(&later);
            (0..WORKERS).for_each(|_| drop(threads.spawn(|| later.works())));
            // More than is copied at once, in places of which none begins where a part does.
            let places = vec![(0x3_0200, 70_000), (0x1_0000, 61_072)];
            assert!(later.takes(request(7, 512, places)).is_ok());
            // Behind the end of the disk.
            assert!(later.takes(request(8, 1 << 20, vec![(0, 512)])).is_ok());
            later.all();
            let mut done = later.done(8);
            done.sort();
            assert_eq!(done, [(7, true), (8, false)]);
            assert!(later.done(8).is_empty());
            // One for both, as it was not asked meanwhile.
            assert_eq!(raised.load(Ordering::SeqCst), 1);
            let at = |place: u64| {
                let mut byte = [0];
                memory.read(place, &mut byte).unwrap();
                byte[0]
            };
            assert_eq!((at(0x3_0200), at(0x3_0200 + 69_999)), (1, 137));
            assert_eq!((at(0x1_0000), at(0x1_0000 + 61_071)), (137, 0));
            let (counts, wrong) = later.told();
            assert_eq!((counts.later, counts.bytes), (2, 131_584));
            assert!(wrong.len() == 1 && wrong[0].contains("0x100000"));

            // It does not stop to hear before all is done.
            assert!(later.takes(request(9, 0, vec![(0, 512)])).is_ok());
            later.is_heard(false);
            assert_eq!(later.done(8), [(9, true)]);
            assert!(later.takes(request(10, 0, vec![(0, 512)])).is_err());
        });
    }

    #[test]
    fn w_fr8_what_is_written_comes_out_of_the_places_that_were_named() {
        let memory = Pool::create(1 << 20).unwrap();
        let disk = Counted::new(1 << 20);
        memory.commit(0, 1 << 20).unwrap();
        memory.write(0x5000, &[5; 512]).unwrap();
        memory.write(0x3000, &[3; 512]).unwrap();
        let later = Later::new(&disk, &memory, Box::new(|| Ok(())));
        later.is_heard(true);
        let request = Request {
            is_write: true,
            ..request(1, 4096, vec![(0x5000, 512), (0x3000, 512)])
        };
        std::thread::scope(|threads| {
            let _over = Over(&later);
            threads.spawn(|| later.works());
            assert!(later.takes(request).is_ok());
            later.all();
        });
        let mut there = [0; 1024];
        disk.read(4096, &mut there).unwrap();
        assert_eq!((there[0], there[511], there[512]), (5, 5, 3));
        assert_eq!(later.told().0.written, 1024);
    }

    #[test]
    fn w_fr8_several_are_seen_to_at_the_same_time() {
        /// Each read waits until as many others are there as well.
        struct Together(Barrier);

        impl Disk for Together {
            fn len(&self) -> u64 {
                1 << 20
            }

            fn id(&self) -> [u8; 16] {
                [0; 16]
            }

            fn read(&self, _: u64, _: &mut [u8]) -> std::io::Result<()> {
                self.0.wait();
                Ok(())
            }

            fn write(&self, _: u64, _: &[u8]) -> std::io::Result<()> {
                Ok(())
            }

            fn keep(&self) -> std::io::Result<()> {
                Ok(())
            }

            fn forget(&self, _: u64, _: u64) -> std::io::Result<()> {
                Ok(())
            }
        }

        let memory = Pool::create(1 << 20).unwrap();
        let disk = Together(Barrier::new(WORKERS));
        let later = Later::new(&disk, &memory, Box::new(|| Ok(())));
        later.is_heard(true);
        std::thread::scope(|threads| {
            let _over = Over(&later);
            (0..WORKERS).for_each(|_| drop(threads.spawn(|| later.works())));
            for tag in 0..2 * WORKERS as u64 {
                let request = request(tag, 0, vec![(0, 512)]);
                assert!(later.takes(request).is_ok());
            }
            later.all();
        });
        let counts = later.told().0;
        assert_eq!(counts.later, 2 * WORKERS as u64);
        assert!(counts.at_once >= WORKERS as u64, "{counts:?}");
    }
}
