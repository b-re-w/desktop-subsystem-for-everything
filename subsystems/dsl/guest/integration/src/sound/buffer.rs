//! The sound an app wrote and that is not played yet, and when more is asked for, as PulseAudio's
//! protocol has it. Everything is in the app's own bytes.

use std::collections::VecDeque;

use pulseaudio::protocol::stream::BufferAttr;

/// The most an app may have waiting.
const MAX_LENGTH: u32 = 4 * 1024 * 1024;

/// A value the app leaves to the server.
const ANY: u32 = u32::MAX;

/// Where a write goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seek {
    /// From where the last write ended.
    Written(i64),
    /// From the stream's first byte.
    Start(i64),
    /// From what plays next.
    Read(i64),
}

/// What the app is told after sound was taken.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Told {
    /// It played its first sound, or its first after it ran out.
    pub started: bool,
    /// It ran out, at this byte of the stream.
    pub underflow: Option<i64>,
    /// Everything it wrote before its request of this number has played.
    pub drained: Option<u32>,
}

#[derive(Debug)]
pub struct Buffer {
    pub attr: BufferAttr,
    frame: usize,
    silence: u8,
    queue: VecDeque<u8>,
    /// The stream's byte at the front of `queue`, and the one the next write goes to.
    read: i64,
    write: i64,
    /// Bytes the app was asked for and has not written.
    asked: usize,
    /// It plays; otherwise it waits until it has `pre_buffering` bytes.
    playing: bool,
    drain: Option<u32>,
}

/// The server's values where the app left them, whole frames, and in the order the protocol
/// needs. `second` is a second of the app's sound.
pub fn playback_attr(asked: BufferAttr, frame: usize, second: usize) -> BufferAttr {
    let frame = frame as u32;
    let whole = |bytes: u32| (bytes / frame).max(1) * frame;
    let ms = |ms: u32| whole((second as u64 * u64::from(ms) / 1000) as u32);
    let or = |value: u32, other: u32| if value == ANY { other } else { value };
    let most = whole(or(asked.max_length, MAX_LENGTH).clamp(frame * 2, MAX_LENGTH.max(frame * 2)));
    // An app that has no wish gets what music players use; the pieces taken are 10 ms long.
    let target = whole(or(asked.target_length, ms(500)).clamp(ms(20).min(most), most));
    let least = whole(or(asked.minimum_request_length, ms(20)).min(target / 2)).min(target);
    let before = or(asked.pre_buffering, target).min(target);
    BufferAttr {
        max_length: most,
        target_length: target,
        pre_buffering: before / frame * frame,
        minimum_request_length: least,
        fragment_size: asked.fragment_size,
    }
}

impl Buffer {
    /// `attr` as [`playback_attr`] gives it. The app is taken to have been asked for the target
    /// length, which the answer to its request for the stream does.
    pub fn new(attr: BufferAttr, frame: usize, silence: u8) -> Buffer {
        Buffer {
            asked: attr.target_length as usize,
            playing: attr.pre_buffering == 0,
            attr,
            frame,
            silence,
            queue: VecDeque::new(),
            read: 0,
            write: 0,
            drain: None,
        }
    }

    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// The stream's byte the next write goes to, and the one that plays next.
    pub fn at(&self) -> (i64, i64) {
        (self.write, self.read)
    }

    /// Whether there is something to play now.
    pub fn plays(&self) -> bool {
        self.playing && self.queue.len() >= self.frame
    }

    /// Takes what the app wrote. False when part of it did not fit.
    pub fn write(&mut self, seek: Seek, data: &[u8]) -> bool {
        self.asked = self.asked.saturating_sub(data.len());
        let at = match seek {
            Seek::Written(by) => self.write.saturating_add(by),
            Seek::Start(at) => at,
            Seek::Read(by) => self.read.saturating_add(by),
        };
        // What was to play already is late, and is left out.
        let late = usize::try_from(self.read.saturating_sub(at)).unwrap_or(0);
        self.write = at.saturating_add(data.len() as i64);
        let data = data.get(late..).unwrap_or(&[]);
        let from = usize::try_from(at.saturating_sub(self.read)).unwrap_or(0);
        let most = self.attr.max_length as usize;
        let fits = data.len().min(most.saturating_sub(from));
        if from <= most {
            if from + fits > self.queue.len() {
                self.queue.resize(from + fits, self.silence);
            }
            for (place, byte) in self.queue.range_mut(from..from + fits).zip(data) {
                *place = *byte;
            }
        }
        if self.queue.len() >= self.attr.pre_buffering as usize {
            self.playing |= !self.queue.is_empty();
        }
        fits == data.len()
    }

    /// Takes up to `bytes` to play, in whole frames, into `sound`.
    pub fn take(&mut self, bytes: usize, sound: &mut Vec<u8>, told: &mut Told, resumed: bool) {
        let bytes = bytes.min(self.queue.len()) / self.frame * self.frame;
        if self.playing && bytes > 0 {
            told.started |= resumed;
            sound.extend(self.queue.drain(..bytes));
            self.read += bytes as i64;
        }
        if self.queue.len() < self.frame {
            if let Some(request) = self.drain.take() {
                told.drained = Some(request);
            } else if self.playing {
                told.underflow = Some(self.read);
            }
            self.playing = self.attr.pre_buffering == 0;
        }
    }

    /// The bytes to ask the app for now, if there is room for enough of them.
    pub fn request(&mut self) -> Option<u32> {
        let has = self.queue.len() + self.asked;
        let room = (self.attr.target_length as usize).saturating_sub(has) / self.frame * self.frame;
        (room > 0 && room >= self.attr.minimum_request_length as usize).then(|| {
            self.asked += room;
            room as u32
        })
    }

    /// Everything written so far is to play, and `request` answered then. True when there is
    /// nothing left to play.
    pub fn drain(&mut self, request: u32) -> bool {
        if self.queue.len() < self.frame {
            return true;
        }
        self.drain = Some(request);
        self.playing = true;
        false
    }

    /// Drops what has not played.
    pub fn flush(&mut self) -> Option<u32> {
        self.queue.clear();
        self.write = self.read;
        self.asked = 0;
        self.playing = self.attr.pre_buffering == 0;
        self.drain.take()
    }

    /// Plays what there is, however little.
    pub fn trigger(&mut self) {
        self.playing = true;
    }

    /// Waits for enough sound again before it plays on.
    pub fn wait_for_more(&mut self) {
        self.playing = self.queue.len() >= self.attr.pre_buffering as usize;
    }

    pub fn set_attr(&mut self, attr: BufferAttr) {
        self.attr = attr;
        self.wait_for_more();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attr(target: u32, before: u32) -> BufferAttr {
        BufferAttr {
            max_length: 1000,
            target_length: target,
            pre_buffering: before,
            minimum_request_length: 20,
            fragment_size: 0,
        }
    }

    fn take(buffer: &mut Buffer, bytes: usize) -> (Vec<u8>, Told) {
        let (mut sound, mut told) = (Vec::new(), Told::default());
        buffer.take(bytes, &mut sound, &mut told, false);
        (sound, told)
    }

    #[test]
    fn lfr5_sound_waits_until_there_is_enough_and_more_is_asked_for() {
        let mut buffer = Buffer::new(attr(100, 60), 4, 0);
        assert!(buffer.write(Seek::Written(0), &[1; 40]));
        assert!(!buffer.plays());
        assert_eq!(buffer.request(), None);
        buffer.write(Seek::Written(0), &[1; 60]);
        assert!(buffer.plays());
        assert_eq!(take(&mut buffer, 16).0.len(), 16);
        assert_eq!(buffer.request(), None);
        take(&mut buffer, 16);
        assert_eq!(buffer.request(), Some(32));
        assert_eq!(buffer.request(), None);
    }

    #[test]
    fn lfr5_an_app_that_writes_too_late_is_told() {
        let mut buffer = Buffer::new(attr(100, 40), 4, 0);
        buffer.write(Seek::Written(0), &[1; 40]);
        let (sound, told) = take(&mut buffer, 80);
        assert_eq!(sound.len(), 40);
        assert_eq!(told.underflow, Some(40));
        assert!(!buffer.plays());
        // It is told once.
        assert_eq!(take(&mut buffer, 80).1, Told::default());
    }

    #[test]
    fn lfr5_a_short_sound_plays_to_its_end_when_the_app_drains_it() {
        let mut buffer = Buffer::new(attr(100, 80), 4, 0);
        assert!(buffer.drain(1));
        buffer.write(Seek::Written(0), &[1; 8]);
        assert!(!buffer.plays());
        assert!(!buffer.drain(7));
        assert!(buffer.plays());
        let (sound, told) = take(&mut buffer, 80);
        assert_eq!(sound.len(), 8);
        assert_eq!((told.drained, told.underflow), (Some(7), None));
    }

    #[test]
    fn lfr5_a_write_may_go_over_or_past_what_waits() {
        let mut buffer = Buffer::new(attr(100, 0), 1, 9);
        buffer.write(Seek::Written(0), &[1; 4]);
        buffer.write(Seek::Written(-2), &[2; 2]);
        buffer.write(Seek::Written(2), &[3; 1]);
        assert_eq!(take(&mut buffer, 4).0, [1, 1, 2, 2]);
        // Two of these three bytes are late.
        buffer.write(Seek::Start(2), &[5, 6, 7]);
        assert_eq!(take(&mut buffer, 10).0, [7, 9, 3]);
        assert_eq!(buffer.at(), (5, 7));
        buffer.write(Seek::Read(0), &[4]);
        assert_eq!(take(&mut buffer, 10).0, [4]);
    }

    #[test]
    fn lfr5_what_waits_has_a_bound() {
        let mut buffer = Buffer::new(attr(100, 0), 1, 0);
        assert!(!buffer.write(Seek::Written(0), &[1; 1001]));
        assert_eq!(buffer.waiting(), 1000);
        assert!(!buffer.write(Seek::Start(i64::MAX), &[1; 8]));
        assert_eq!(buffer.waiting(), 1000);
    }

    #[test]
    fn lfr5_an_app_without_a_wish_gets_the_servers_values() {
        let any = BufferAttr {
            max_length: ANY,
            target_length: ANY,
            pre_buffering: ANY,
            minimum_request_length: ANY,
            fragment_size: ANY,
        };
        let attr = playback_attr(any, 4, 192_000);
        assert_eq!(attr.target_length, 96_000);
        assert_eq!(attr.pre_buffering, attr.target_length);
        assert_eq!(attr.minimum_request_length, 3_840);
        let tiny = BufferAttr {
            max_length: 1,
            target_length: 0,
            pre_buffering: 3,
            minimum_request_length: 0,
            fragment_size: 0,
        };
        let attr = playback_attr(tiny, 4, 192_000);
        assert!(attr.target_length >= 4 && attr.target_length <= attr.max_length);
        assert!(attr.minimum_request_length >= 4);
    }
}
