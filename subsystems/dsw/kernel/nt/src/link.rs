//! What a program of the guest and the host tell each other: whole messages, each way in its order. What is in them is
//! for the two ends to know.
//!
//! In the guest the driver of the disk (`guest/disk`) carries them. It is there in every start, and Windows' own port
//! driver has a documented request for this: one that waits in the driver until there is something for the program. Only
//! the system's own programs are heard there. A message of the guest's comes here by one instruction. One for the guest
//! waits here, and where a program waits for it, a line of the device of our input driver ([`LINE`]) has the guest come
//! for it. So nobody asks while there is nothing, on either side.
//!
//! Large things, such as the picture of a window, do not come as messages. A program lends memory for them, which the
//! driver holds where it is, and the host reads it there ([`Link::read_lent`]) until the program takes it back.
//!
//! Nothing that the guest says is believed. A message has a length of at most [`LONGEST`], and only so many wait here: the
//! guest keeps the next one until there is room. The other end may be gone at any time.

use dsx_memory::{Pool, PAGE};
use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The port that the driver asks by, which no device ever had.
pub const PORT: u16 = 0xE9;
/// The line of the unit for the interrupts of devices that has the guest come: the second of the input's device.
pub(crate) const LINE: u32 = 17;

// What it asks, in the first register of a function, with how many bytes there are at an address in the last two.
/// A program begins. What was before is over.
const OPEN: u64 = 0;
/// A message of the guest's.
const SEND: u64 = 1;
/// The next message for the guest, for which there is so much room.
const NEXT: u64 = 2;
/// The program is gone.
const CLOSE: u64 = 3;
/// It lends memory by a number, whose pages are listed by theirs, and takes it back.
const LEND: u64 = 4;
const BACK: u64 = 5;

// What is answered. For the next message it is its length, or 0 while there is none.
const DONE: u32 = 0;
/// There is no room now. The guest comes again when its line is raised.
const LATER: u32 = 1;
/// The host has ended it, or nobody began.
const OVER: u32 = u32::MAX - 2;
/// The next message is longer than the room for it, and stays.
const TOO_LONG: u32 = u32::MAX - 1;
/// It was not done, which is also what a port that nobody is at says.
const WRONG: u32 = u32::MAX;

/// The longest message, which the driver knows as well.
pub const LONGEST: usize = 512 << 10;
/// How many bytes wait at the most in each direction, and how many messages.
const MOST: usize = 4 * LONGEST;
const MOST_MESSAGES: usize = 4096;
/// How many pages may be lent by one number, and by all, and how many numbers there may be.
const MOST_PAGES: usize = 16 << 10;
const MOST_LENT: usize = 128 << 10;
const MOST_IMAGES: usize = 4096;

/// Has the guest's processor hear of the line.
pub type Raises = crate::input::Raises;

/// Messages that wait, in their order.
#[derive(Default)]
struct Waiting {
    all: VecDeque<Vec<u8>>,
    len: usize,
}

impl Waiting {
    /// Whether one of `len` bytes may wait as well.
    fn has_room(&self, len: usize) -> bool {
        self.all.is_empty() || self.len + len <= MOST && self.all.len() < MOST_MESSAGES
    }

    fn put(&mut self, one: Vec<u8>) {
        self.len += one.len();
        self.all.push_back(one);
    }

    fn take(&mut self) -> Option<Vec<u8>> {
        let one = self.all.pop_front()?;
        self.len -= one.len();
        Some(one)
    }
}

#[derive(Default)]
struct Held {
    raises: Option<Raises>,
    /// Which program of the guest's it is, counted, and whether it is there.
    number: u64,
    is_open: bool,
    /// The guest's start is over, and no other program comes.
    is_over: bool,
    /// The guest was told that there is nothing for it, or no room: it comes again when it hears of it.
    waits: bool,
    for_guest: Waiting,
    of_guest: Waiting,
    /// The places of the pages that are lent, by their numbers.
    lent: HashMap<u64, Vec<u64>>,
}

impl Held {
    /// Has a guest that waits come again.
    fn wakes(&mut self) -> std::io::Result<()> {
        match std::mem::take(&mut self.waits) {
            true => self.raises.as_ref().map_or(Ok(()), |raises| raises()),
            false => Ok(()),
        }
    }

    fn ends(&mut self) {
        self.is_open = false;
        self.for_guest = Waiting::default();
        self.of_guest = Waiting::default();
        self.lent.clear();
    }
}

/// Why the host got nothing, or could not say something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Not {
    /// Nothing came in the time that was given.
    Yet,
    /// The program that it was with is gone, or another one is there now.
    There,
    /// It is longer than [`LONGEST`], or empty.
    Fit,
}

/// The way between the programs of a guest and the host. Any thread of the host's may use it.
#[derive(Default)]
pub struct Link {
    held: Mutex<Held>,
    changed: Condvar,
}

impl Link {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The guest begins, and `raises` has its processor hear of the line. The programs are still counted on.
    pub fn begins(&self, raises: Raises) {
        let mut held = self.held();
        held.ends();
        (held.raises, held.waits, held.is_over) = (Some(raises), false, false);
        drop(held);
        self.changed.notify_all();
    }

    /// The guest is no more: whoever waits here hears that.
    pub fn over(&self) {
        let mut held = self.held();
        held.ends();
        (held.raises, held.is_over) = (None, true);
        drop(held);
        self.changed.notify_all();
    }

    /// Waits until `is_so`, at most as long as `most`. `None` when that is over.
    fn until(
        &self,
        most: Option<Duration>,
        is_so: impl Fn(&Held) -> bool,
    ) -> Option<MutexGuard<'_, Held>> {
        let end = most.map(|most| Instant::now() + most);
        let mut held = self.held();
        while !is_so(&held) {
            held = match end {
                None => self
                    .changed
                    .wait(held)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(end) => {
                    let left = end.checked_duration_since(Instant::now())?;
                    let waited = self.changed.wait_timeout(held, left);
                    waited.unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
        Some(held)
    }

    /// Waits for a program that is another one than that of the number `last`, and gives its number.
    pub fn accept(&self, last: u64, most: Option<Duration>) -> Result<u64, Not> {
        let is_so = |held: &Held| held.is_over || held.is_open && held.number != last;
        let held = self.until(most, is_so).ok_or(Not::Yet)?;
        match held.is_over {
            true => Err(Not::There),
            false => Ok(held.number),
        }
    }

    /// The next message of the program of the number `with`.
    pub fn recv(&self, with: u64, most: Option<Duration>) -> Result<Vec<u8>, Not> {
        let is_with = |held: &Held| held.is_open && held.number == with;
        let is_so = |held: &Held| !is_with(held) || !held.of_guest.all.is_empty();
        let mut held = self.until(most, is_so).ok_or(Not::Yet)?;
        if !is_with(&held) {
            return Err(Not::There);
        }
        let one = held.of_guest.take().ok_or(Not::Yet)?;
        // A guest that was held up goes on.
        held.wakes().map_err(|_| Not::There)?;
        Ok(one)
    }

    /// Says `message` to the program of the number `with`. It waits while the guest takes nothing.
    pub fn send(&self, with: u64, message: Vec<u8>) -> Result<(), Not> {
        if message.is_empty() || message.len() > LONGEST {
            return Err(Not::Fit);
        }
        let is_with = |held: &Held| held.is_open && held.number == with;
        let is_so = |held: &Held| !is_with(held) || held.for_guest.has_room(message.len());
        let mut held = self.until(None, is_so).ok_or(Not::Yet)?;
        if !is_with(&held) {
            return Err(Not::There);
        }
        held.for_guest.put(message);
        held.wakes().map_err(|_| Not::There)
    }

    /// Ends it with the program of the number `with`, which hears of it.
    pub fn close(&self, with: u64) {
        let mut held = self.held();
        if !held.is_open || held.number != with {
            return;
        }
        held.ends();
        // One that cannot be told is gone as well.
        let _ = held.wakes();
        drop(held);
        self.changed.notify_all();
    }

    /// The pages of these numbers are lent as `image`, in a memory of `room` bytes.
    fn lends(&self, image: u64, pages: &[u64], room: u64) -> Result<u32, String> {
        let mut held = self.held();
        if !held.is_open {
            return Ok(OVER);
        }
        let all: usize = held.lent.values().map(Vec::len).sum();
        let is_too_much = all + pages.len() > MOST_LENT || held.lent.len() == MOST_IMAGES;
        if image == 0 || held.lent.contains_key(&image) || is_too_much {
            return Err(format!(
                "a program of the guest lends {} pages as {image}, which cannot be",
                pages.len()
            ));
        }
        let place = |page: &u64| page.checked_mul(PAGE).filter(|at| *at < room);
        let places: Option<Vec<u64>> = pages.iter().map(place).collect();
        let places = places.ok_or("a program of the guest lends memory that it has not")?;
        held.lent.insert(image, places);
        Ok(DONE)
    }

    /// How many bytes are lent as `image`. `None` when nothing is.
    pub fn lent_len(&self, image: u32) -> Option<u64> {
        let held = self.held();
        let pages = held.lent.get(&u64::from(image))?;
        Some(pages.len() as u64 * PAGE)
    }

    /// The places in the guest's memory of the pages that are lent as `image`. They are the guest's again when the program
    /// takes them back, so what is read there later is some memory of the guest's.
    pub fn lent_pages(&self, image: u32) -> Option<Vec<u64>> {
        self.held().lent.get(&u64::from(image)).cloned()
    }

    /// Fills `into` with what is lent as `image` in `memory`, from `at` on. `None` when it is not lent, or not so far. The
    /// guest may write there meanwhile, so it is only what a picture is made of, and nothing that anybody counts on.
    pub fn read_lent(&self, memory: &Pool, image: u32, at: u64, into: &mut [u8]) -> Option<()> {
        // The guest gets none of it back while this reads.
        let held = self.held();
        let pages = held.lent.get(&u64::from(image))?;
        let end = at.checked_add(into.len() as u64)?;
        (end <= pages.len() as u64 * PAGE).then_some(())?;
        let mut done = 0;
        while done < into.len() {
            let now = at + done as u64;
            let len = (PAGE - now % PAGE).min((into.len() - done) as u64) as usize;
            let place = pages.get((now / PAGE) as usize)? + now % PAGE;
            memory.commit(place, len as u64).ok()?;
            memory.read(place, &mut into[done..done + len]).ok()?;
            done += len;
        }
        Some(())
    }

    /// The program is gone, however it ended.
    fn gone(&self) -> u32 {
        let mut held = self.held();
        held.ends();
        held.waits = false;
        drop(held);
        self.changed.notify_all();
        DONE
    }

    fn open(&self) -> u32 {
        let mut held = self.held();
        held.ends();
        held.waits = false;
        held.number += 1;
        held.is_open = true;
        drop(held);
        self.changed.notify_all();
        DONE
    }

    /// A message of `len` bytes comes, which `read` gets out of the guest's memory.
    fn takes(
        &self,
        len: u64,
        read: impl FnOnce(&mut [u8]) -> Result<(), String>,
    ) -> Result<u32, String> {
        let long = usize::try_from(len).ok().filter(|len| *len <= LONGEST);
        let Some(long) = long.filter(|long| *long != 0) else {
            return Err(format!("a program of the guest says {len} bytes at once"));
        };
        let mut held = self.held();
        if !held.is_open {
            return Ok(OVER);
        }
        if !held.of_guest.has_room(long) {
            held.waits = true;
            return Ok(LATER);
        }
        let mut message = vec![0; long];
        read(&mut message)?;
        held.of_guest.put(message);
        drop(held);
        self.changed.notify_all();
        Ok(DONE)
    }

    /// The guest has `room` for the next message, and `put` puts it there.
    fn gives(
        &self,
        room: u64,
        put: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<u32, String> {
        let mut held = self.held();
        if !held.is_open {
            return Ok(OVER);
        }
        let Some(next) = held.for_guest.all.front() else {
            held.waits = true;
            return Ok(0);
        };
        if next.len() as u64 > room {
            return Ok(TOO_LONG);
        }
        put(next)?;
        let len = next.len() as u32;
        held.for_guest.take();
        drop(held);
        self.changed.notify_all();
        Ok(len)
    }
}

/// Does what the driver asks in `given`, for a processor whose tables are at `tables`. What it is answered, and what went
/// wrong, for whoever runs the kernel to tell.
pub fn answer(link: &Link, memory: &Pool, tables: u64, given: [u64; 4]) -> (u32, Option<String>) {
    let [what, one, len, address] = given;
    let nothing = || format!("the driver of the link has nothing at {address:#x}");
    let done = match what {
        OPEN => Ok(link.open()),
        CLOSE => Ok(link.gone()),
        SEND => link.takes(len, |into| {
            crate::space::read_all(memory, tables, address, into).ok_or_else(nothing)
        }),
        NEXT => link.gives(len, |message| {
            crate::space::write(memory, tables, address, message).ok_or_else(nothing)
        }),
        LEND if len % 8 == 0 && (1..=MOST_PAGES as u64 * 8).contains(&len) => {
            let mut listed = vec![0; len as usize];
            let read = crate::space::read_all(memory, tables, address, &mut listed);
            read.ok_or_else(nothing).and_then(|()| {
                let numbers = listed.chunks_exact(8);
                let numbers = numbers.map(|one| crate::bytes::u64_at(one, 0).unwrap_or(u64::MAX));
                link.lends(one, &numbers.collect::<Vec<_>>(), memory.len())
            })
        }
        BACK => {
            link.held().lent.remove(&one);
            Ok(DONE)
        }
        what => Err(format!(
            "the driver of the link asks for {what}, with {len} bytes"
        )),
    };
    match done {
        Ok(answer) => (answer, None),
        Err(why) => (WRONG, Some(why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    /// A link whose guest begins, with how often its line was raised.
    fn begun() -> (Link, Arc<AtomicU32>) {
        let (link, raised) = (Link::default(), Arc::new(AtomicU32::new(0)));
        let count = Arc::clone(&raised);
        link.begins(Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        (link, raised)
    }

    fn says(link: &Link, message: &[u8]) -> u32 {
        let read = |into: &mut [u8]| {
            into.copy_from_slice(message);
            Ok(())
        };
        link.takes(message.len() as u64, read).unwrap()
    }

    fn hears(link: &Link, room: u64) -> (u32, Vec<u8>) {
        let mut got = Vec::new();
        let put = |message: &[u8]| {
            got = message.to_vec();
            Ok(())
        };
        let answer = link.gives(room, put).unwrap();
        (answer, got)
    }

    const NOW: Option<Duration> = Some(Duration::ZERO);

    #[test]
    fn w_fr5_messages_go_both_ways_in_their_order_and_raise_the_line_once_for_who_waits() {
        let (link, raised) = begun();
        assert_eq!(link.accept(0, NOW), Err(Not::Yet));
        // Before a program began there is nobody.
        assert_eq!((says(&link, b"a"), hears(&link, 9).0), (OVER, OVER));
        assert_eq!(link.open(), DONE);
        let with = link.accept(0, None).unwrap();
        assert_eq!(says(&link, b"one"), DONE);
        assert_eq!(says(&link, b"two"), DONE);
        assert_eq!(link.recv(with, None).unwrap(), b"one");
        assert_eq!(link.recv(with, None).unwrap(), b"two");
        assert_eq!(link.recv(with, NOW), Err(Not::Yet));
        // Nobody waits in the guest yet, so nobody is woken.
        link.send(with, b"three".to_vec()).unwrap();
        assert_eq!(raised.load(Ordering::SeqCst), 0);
        // One that is too long for the room stays.
        assert_eq!(hears(&link, 4).0, TOO_LONG);
        assert_eq!(hears(&link, 5), (5, b"three".to_vec()));
        assert_eq!(hears(&link, 5).0, 0);
        link.send(with, b"four".to_vec()).unwrap();
        link.send(with, b"five".to_vec()).unwrap();
        assert_eq!(raised.load(Ordering::SeqCst), 1);
        assert_eq!(hears(&link, 9).1, b"four");
        assert_eq!(hears(&link, 9).1, b"five");
        assert_eq!(link.send(with, Vec::new()), Err(Not::Fit));
        assert_eq!(link.send(with, vec![0; LONGEST + 1]), Err(Not::Fit));
    }

    #[test]
    fn w_fr5_a_guest_that_says_too_much_is_held_up_and_the_host_goes_on() {
        let (link, raised) = begun();
        link.open();
        let with = link.accept(0, None).unwrap();
        let long = vec![7; LONGEST];
        for _ in 0..MOST / LONGEST {
            assert_eq!(says(&link, &long), DONE);
        }
        // There is no room, and nothing of it is read.
        let unread = link.takes(1, |_| panic!("it is read"));
        assert_eq!(unread, Ok(LATER));
        assert_eq!(link.recv(with, None).unwrap().len(), LONGEST);
        assert_eq!(raised.load(Ordering::SeqCst), 1);
        assert_eq!(says(&link, b"a"), DONE);
        // Lengths that no message has.
        for len in [0, LONGEST as u64 + 1, u64::MAX] {
            assert!(link.takes(len, |_| panic!("it is read")).is_err());
        }
        // One whose memory is not there did not come.
        let waits = link.held().of_guest.all.len();
        assert!(link.takes(3, |_| Err("nothing".to_owned())).is_err());
        assert_eq!(link.held().of_guest.all.len(), waits);
        // Many short ones are too many as well.
        link.open();
        for _ in 0..MOST_MESSAGES {
            assert_eq!(says(&link, b"a"), DONE);
        }
        assert_eq!(says(&link, b"a"), LATER);
    }

    #[test]
    fn w_fr5_another_program_and_the_end_are_heard_by_whoever_waits() {
        let (link, raised) = begun();
        link.open();
        let with = link.accept(0, None).unwrap();
        assert_eq!(hears(&link, 9).0, 0);
        std::thread::scope(|threads| {
            let waits = threads.spawn(|| link.recv(with, None));
            link.open();
            assert_eq!(waits.join().unwrap(), Err(Not::There));
        });
        assert_eq!(link.send(with, b"a".to_vec()), Err(Not::There));
        let other = link.accept(with, None).unwrap();
        assert_ne!(other, with);
        // What the host ends is heard in the guest, which waits.
        assert_eq!(hears(&link, 9).0, 0);
        link.close(with);
        assert_eq!(raised.load(Ordering::SeqCst), 0);
        link.close(other);
        assert_eq!(
            (raised.load(Ordering::SeqCst), hears(&link, 9).0),
            (1, OVER)
        );
        // One that ends without a word is heard of as well, and the next one is another.
        link.open();
        let last = link.accept(other, None).unwrap();
        std::thread::scope(|threads| {
            let waits = threads.spawn(|| link.recv(last, None));
            link.gone();
            assert_eq!(waits.join().unwrap(), Err(Not::There));
        });
        assert_eq!(link.accept(last, NOW), Err(Not::Yet));
        std::thread::scope(|threads| {
            let waits = threads.spawn(|| link.accept(other, None));
            link.over();
            assert_eq!(waits.join().unwrap(), Err(Not::There));
        });
    }

    #[test]
    fn w_fr5_memory_that_is_lent_is_read_where_it_is_until_it_is_taken_back() {
        let memory = Pool::create(4 << 20).unwrap();
        memory.commit(0, 4 << 20).unwrap();
        let last = memory.len() / PAGE - 1;
        // Two pages that are not behind one another.
        for (page, byte) in [(9, 1u8), (4, 2)] {
            memory
                .write(page * PAGE, &vec![byte; PAGE as usize])
                .unwrap();
        }
        let (link, _) = begun();
        let read = |at: u64, len: usize| {
            let mut into = vec![0; len];
            link.read_lent(&memory, 7, at, &mut into).map(|()| into)
        };
        // Before a program began nobody lends anything.
        assert_eq!(link.lends(7, &[9, 4], memory.len()), Ok(OVER));
        link.open();
        assert_eq!(read(0, 1), None);
        assert_eq!(link.lends(7, &[9, 4], memory.len()), Ok(DONE));
        assert_eq!(link.lent_len(7), Some(2 * PAGE));
        assert_eq!(read(PAGE - 1, 3), Some(vec![1, 2, 2]));
        assert_eq!(read(2 * PAGE - 1, 1), Some(vec![2]));
        for (at, len) in [(2 * PAGE, 1), (2 * PAGE - 1, 2), (u64::MAX, 1)] {
            assert_eq!(read(at, len), None, "{at}");
        }
        // A number that there is, none, memory that the guest has not, and too much of it.
        for (image, pages) in [
            (7, vec![1]),
            (0, vec![1]),
            (8, vec![last + 1]),
            (8, vec![u64::MAX]),
            (8, vec![1; MOST_LENT]),
        ] {
            assert!(link.lends(image, &pages, memory.len()).is_err(), "{image}");
        }
        assert_eq!(answer(&link, &memory, 0, [BACK, 7, 0, 0]), (DONE, None));
        assert_eq!(read(0, 1), None);
        // With the program all that it lent is its own again.
        assert_eq!(link.lends(7, &[last], memory.len()), Ok(DONE));
        link.gone();
        assert_eq!(read(0, 1), None);
        for wrong in [[LEND, 7, 12, 0], [LEND, 7, 0, 0], [LEND, 7, 8 << 20, 0]] {
            assert_eq!(answer(&link, &memory, 0, wrong).0, WRONG);
        }
    }
}
