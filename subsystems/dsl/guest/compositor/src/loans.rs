//! What the host reads of the apps' own memory: which buffer is lent next, and which frames it
//! still reads.
//!
//! The kernel hands lent pages to the host in no order, so one buffer is lent at a time and the
//! next follows the host's answer. A buffer that is in no frame the host still reads is the app's
//! to draw in again.

use std::collections::{HashMap, VecDeque};

/// The part of a buffer's memory that is lent: whole pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pages {
    pub address: u64,
    pub length: u64,
    /// Where the buffer's first pixel is in them.
    pub offset: u64,
}

/// The pages of a buffer whose first pixel is at `address`, with rows `stride` bytes apart.
/// `room` is how much of the app's memory follows that pixel. `None` when a row would be outside
/// of it, or the numbers make no picture.
pub fn pages(
    address: u64,
    room: u64,
    stride: u32,
    size: (u32, u32),
    pixel: u32,
    page: u64,
) -> Option<Pages> {
    let row = u64::from(size.0) * u64::from(pixel);
    if row == 0 || size.1 == 0 || u64::from(stride) < row {
        return None;
    }
    let bytes = u64::from(stride) * u64::from(size.1 - 1) + row;
    if bytes > room {
        return None;
    }
    let first = address & !(page - 1);
    let end = address.checked_add(bytes)?.checked_next_multiple_of(page)?;
    Some(Pages {
        address: first,
        length: end - first,
        offset: address - first,
    })
}

/// The buffers that wait to be lent, and the frames the host has.
#[derive(Debug)]
pub struct Loans<B> {
    last: u32,
    waiting: VecDeque<(u32, B)>,
    /// The one the host has not answered yet.
    out: Option<u32>,
    last_frame: u64,
    /// The frames of each display that the host has not read, each with its buffers.
    frames: HashMap<u32, VecDeque<(u64, Vec<u32>)>>,
}

impl<B> Default for Loans<B> {
    fn default() -> Self {
        Loans {
            last: 0,
            waiting: VecDeque::new(),
            out: None,
            last_frame: 0,
            frames: HashMap::new(),
        }
    }
}

impl<B> Loans<B> {
    /// A name for an image. The upper half names the apps' GPU buffers.
    pub fn name(&mut self) -> u32 {
        self.last = (self.last + 1) & 0x7fff_ffff;
        self.last = self.last.max(1);
        self.last
    }

    /// `buffer` is lent, as `image`, once its turn comes.
    pub fn lend(&mut self, image: u32, buffer: B) {
        self.waiting.push_back((image, buffer));
    }

    /// The buffer to lend now, when the host answered for the one before.
    pub fn take_next(&mut self) -> Option<(u32, B)> {
        if self.out.is_some() {
            return None;
        }
        let next = self.waiting.pop_front()?;
        self.out = Some(next.0);
        Some(next)
    }

    /// The host has the pages of `image`, or they were not lent.
    pub fn answered(&mut self, image: u32) {
        if self.out == Some(image) {
            self.out = None;
        }
    }

    /// The app's buffer is gone. Whether the host was told of it, and so has to hear this.
    pub fn gone(&mut self, image: u32) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|(waits, _)| *waits != image);
        before == self.waiting.len()
    }

    /// The number of the window's next frame, which is made of `images`.
    pub fn sent(&mut self, display: u32, images: Vec<u32>) -> u64 {
        self.last_frame += 1;
        let sent = self.frames.entry(display).or_default();
        sent.push_back((self.last_frame, images));
        self.last_frame
    }

    /// The host read this frame and those before it.
    pub fn read(&mut self, display: u32, frame: u64) {
        if let Some(sent) = self.frames.get_mut(&display) {
            while sent.front().is_some_and(|(sent, _)| *sent <= frame) {
                sent.pop_front();
            }
        }
    }

    /// The window is gone, and the host shows nothing of it any more.
    pub fn ended(&mut self, display: u32) {
        self.frames.remove(&display);
    }

    /// Whether the host may still read `image`.
    pub fn busy(&self, image: u32) -> bool {
        (self.frames.values())
            .flatten()
            .any(|(_, images)| images.contains(&image))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr4_a_buffer_is_lent_as_the_whole_pages_it_is_in() {
        let all = pages(0x7000_0000 + 5000, 9000, 40, (10, 80), 4, 4096).unwrap();
        assert_eq!(
            all,
            Pages {
                address: 0x7000_1000,
                length: 8192,
                offset: 904
            }
        );
        assert_eq!(
            pages(0x1000, 4096, 4, (1, 1), 4, 4096).unwrap().length,
            4096
        );
        // It ends with its last pixel, not with its last row's stride.
        assert!(pages(0x1000, 4 * 100 + 16, 100, (4, 5), 4, 4096).is_some());
    }

    #[test]
    fn l_fr4_a_buffer_that_does_not_lie_in_its_memory_is_not_lent() {
        assert_eq!(pages(0x1000, 4 * 100 + 15, 100, (4, 5), 4, 4096), None);
        assert_eq!(pages(0x1000, u64::MAX, 15, (4, 5), 4, 4096), None);
        assert_eq!(pages(0x1000, 4096, 0, (0, 5), 4, 4096), None);
        assert_eq!(pages(0x1000, 4096, 16, (4, 0), 4, 4096), None);
        assert_eq!(
            pages(u64::MAX - 100, u64::MAX, 400, (100, 100), 4, 4096),
            None
        );
    }

    #[test]
    fn l_fr4_one_buffer_is_lent_at_a_time() {
        let mut loans = Loans::default();
        let (first, second) = (loans.name(), loans.name());
        loans.lend(first, "first");
        loans.lend(second, "second");
        assert_eq!(loans.take_next(), Some((first, "first")));
        assert_eq!(loans.take_next(), None);
        // An answer to something else changes nothing.
        loans.answered(second);
        assert_eq!(loans.take_next(), None);
        loans.answered(first);
        assert_eq!(loans.take_next(), Some((second, "second")));
    }

    #[test]
    fn l_fr4_the_host_hears_the_end_of_the_buffers_it_heard_of() {
        let mut loans = Loans::default();
        let (told, not) = (loans.name(), loans.name());
        loans.lend(told, ());
        loans.lend(not, ());
        loans.take_next();
        assert!(loans.gone(told));
        assert!(!loans.gone(not));
        loans.answered(told);
        assert_eq!(loans.take_next(), None);
    }

    #[test]
    fn l_fr4_a_buffer_is_the_apps_again_once_no_frame_the_host_reads_has_it() {
        let mut loans = Loans::<()>::default();
        let one = loans.sent(7, vec![1, 2]);
        let two = loans.sent(7, vec![2, 3]);
        loans.sent(8, vec![4]);
        assert!(loans.busy(1) && loans.busy(2) && loans.busy(3));
        loans.read(7, one);
        assert!(!loans.busy(1) && loans.busy(2));
        loans.read(7, two);
        assert!(!loans.busy(2) && !loans.busy(3) && loans.busy(4));
        loans.ended(8);
        assert!(!loans.busy(4));
    }
}
