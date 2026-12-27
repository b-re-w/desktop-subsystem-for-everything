//! Unpacking one part of a file as the systems' images have them (LZX in parts of 32 KiB, each by itself),
//! after its maker's description of the form.

/// How long a part is unpacked.
pub const CHUNK: usize = 1 << 15;

/// The letters, and the lengths and distances of what is repeated: eight for each of thirty slots.
const LETTERS: usize = 256;
const MAIN: usize = LETTERS + 30 * 8;
const LENGTHS: usize = 249;
/// The code of a call instruction, and how long its maker takes a file to be, by which such calls are
/// changed before they are packed.
const CALL: u8 = 0xE8;
const CALLS_REACH: i32 = 12_000_000;

/// The bits of a part: units of 16 of them, each from its highest one down.
struct Bits<'a> {
    bytes: &'a [u8],
    held: u32,
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            held: 0,
            count: 0,
        }
    }

    /// The next `count` bits, 17 at most.
    fn take(&mut self, count: u32) -> Option<u32> {
        while self.count < count {
            let ([low, high], rest) = self.bytes.split_first_chunk()?;
            self.bytes = rest;
            self.held = self.held << 16 | u32::from(u16::from_le_bytes([*low, *high]));
            self.count += 16;
        }
        self.count -= count;
        let bits = self.held >> self.count & ((1 << count) - 1);
        self.held &= (1 << self.count) - 1;
        Some(bits)
    }

    /// Goes on with whole bytes: what is left of the unit is left out, or a whole one when nothing is.
    fn aligned(&mut self) -> Option<()> {
        if self.count == 0 {
            self.take(16)?;
        }
        (self.held, self.count) = (0, 0);
        Some(())
    }

    fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    fn word(&mut self) -> Option<u32> {
        let bytes = self.bytes(4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

/// A code whose symbols have the lengths that are told, the shorter ones and the earlier ones first.
struct Code {
    /// How many symbols there are of each length.
    counts: [u16; 17],
    symbols: Vec<u16>,
}

impl Code {
    /// `None` for lengths that no code has.
    fn new(lengths: &[u8]) -> Option<Code> {
        let mut counts = [0u16; 17];
        for len in lengths {
            *counts.get_mut(usize::from(*len))? += 1;
        }
        counts[0] = 0;
        let mut left = 1i32;
        for count in &counts[1..] {
            left = left * 2 - i32::from(*count);
            if left < 0 {
                return None;
            }
        }
        let mut symbols: Vec<u16> = (0..lengths.len() as u16)
            .filter(|symbol| lengths[usize::from(*symbol)] != 0)
            .collect();
        symbols.sort_by_key(|symbol| lengths[usize::from(*symbol)]);
        Some(Code { counts, symbols })
    }

    fn next(&self, bits: &mut Bits) -> Option<usize> {
        let (mut code, mut first, mut before) = (0, 0, 0);
        for count in &self.counts[1..] {
            let count = u32::from(*count);
            code |= bits.take(1)?;
            if code < first + count {
                return Some((*self.symbols.get((before + code - first) as usize)?).into());
            }
            before += count;
            first = (first + count) * 2;
            code *= 2;
        }
        None
    }
}

/// Reads the lengths of a code, which are told by how they differ from those of the block before.
fn lengths(bits: &mut Bits, lengths: &mut [u8]) -> Option<()> {
    let mut own = [0; 20];
    for len in &mut own {
        *len = bits.take(4)? as u8;
    }
    let code = Code::new(&own)?;
    // One that is shorter by `by`, and 16 is one more.
    let changed = |old: u8, by: usize| (17 + old - by as u8) % 17;
    let mut at = 0;
    while at < lengths.len() {
        let (count, len) = match code.next(bits)? {
            by @ 0..=16 => (1, changed(lengths[at], by)),
            17 => (4 + bits.take(4)? as usize, 0),
            18 => (20 + bits.take(5)? as usize, 0),
            _ => {
                let count = 4 + bits.take(1)? as usize;
                let by = code.next(bits).filter(|by| *by <= 16)?;
                (count, changed(lengths[at], by))
            }
        };
        let end = lengths.len().min(at + count);
        lengths[at..end].fill(len);
        at = end;
    }
    Some(())
}

/// The distance that slot `slot` begins at, and how many bits say how much more it is.
fn slot(slot: usize) -> (usize, u32) {
    match slot {
        0..4 => (slot, 0),
        _ => {
            let bits = slot as u32 / 2 - 1;
            ((2 + slot % 2) << bits, bits)
        }
    }
}

/// The `len` bytes that `packed` stands for, [`CHUNK`] at most. `None` when it stands for none.
pub fn unpack(packed: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut bits = Bits::new(packed);
    let mut all: Vec<u8> = Vec::with_capacity(len);
    let (mut main, mut long) = ([0; MAIN], [0; LENGTHS]);
    let mut last = [1usize; 3];
    while all.len() < len {
        let kind = bits.take(3)?;
        let count = match bits.take(1)? {
            1 => CHUNK,
            _ => bits.take(16)? as usize,
        };
        let end = all.len().checked_add(count).filter(|end| *end <= len)?;
        if kind == 3 {
            bits.aligned()?;
            for one in &mut last {
                *one = bits.word()? as usize;
            }
            all.extend_from_slice(bits.bytes(count)?);
            if count % 2 != 0 {
                bits.bytes(1)?;
            }
            continue;
        }
        let low = match kind {
            1 => None,
            2 => {
                let mut low = [0; 8];
                for len in &mut low {
                    *len = bits.take(3)? as u8;
                }
                Some(Code::new(&low)?)
            }
            _ => return None,
        };
        lengths(&mut bits, &mut main[..LETTERS])?;
        lengths(&mut bits, &mut main[LETTERS..])?;
        lengths(&mut bits, &mut long)?;
        let (letters, longer) = (Code::new(&main)?, Code::new(&long)?);
        while all.len() < end {
            let symbol = letters.next(&mut bits)?;
            let Some(symbol) = symbol.checked_sub(LETTERS) else {
                all.push(symbol as u8);
                continue;
            };
            let count = match symbol % 8 {
                7 => 9 + longer.next(&mut bits)?,
                short => 2 + short,
            };
            let from = match symbol / 8 {
                again @ 0..3 => {
                    last.swap(0, again);
                    last[0]
                }
                number => {
                    let (first, extra) = slot(number);
                    let more = match &low {
                        Some(low) if extra >= 3 => {
                            (bits.take(extra - 3)? as usize) << 3 | low.next(&mut bits)?
                        }
                        _ => bits.take(extra)? as usize,
                    };
                    last = [first + more - 2, last[0], last[1]];
                    last[0]
                }
            };
            if from == 0 || from > all.len() || all.len() + count > end {
                return None;
            }
            for _ in 0..count {
                all.push(all[all.len() - from]);
            }
        }
    }
    undo_calls(&mut all);
    Some(all)
}

/// Where a call goes was made a place in the file for the packing, and is a distance again.
fn undo_calls(all: &mut [u8]) {
    let mut at = 0;
    while at + 10 < all.len() {
        if all[at] != CALL {
            at += 1;
            continue;
        }
        let here = at as i32;
        let place = i32::from_le_bytes([all[at + 1], all[at + 2], all[at + 3], all[at + 4]]);
        if (-here..CALLS_REACH).contains(&place) {
            let distance = if place >= 0 {
                place - here
            } else {
                place + CALLS_REACH
            };
            all[at + 1..at + 5].copy_from_slice(&distance.to_le_bytes());
        }
        at += 5;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Writes bits as [`Bits`] reads them.
    #[derive(Default)]
    pub struct Writes {
        bytes: Vec<u8>,
        held: u32,
        count: u32,
    }

    impl Writes {
        fn put(&mut self, bits: u32, count: u32) {
            for at in (0..count).rev() {
                self.held = self.held << 1 | bits >> at & 1;
                self.count += 1;
                if self.count == 16 {
                    self.bytes.extend((self.held as u16).to_le_bytes());
                    (self.held, self.count) = (0, 0);
                }
            }
        }

        fn end(mut self) -> Vec<u8> {
            while self.count != 0 {
                self.put(0, 1);
            }
            self.bytes
        }

        /// The same length for `count` symbols, none for the rest. In the code of lengths the numbers 0, 8, 17
        /// and 18 have two bits each.
        fn lengths(&mut self, of: &[bool]) {
            for number in 0..20 {
                self.put(
                    if [0, 8, 17, 18].contains(&number) {
                        2
                    } else {
                        0
                    },
                    4,
                );
            }
            for is_one in of {
                // From none to nine bits is eight fewer, as they go round; and none stays none.
                self.put(if *is_one { 1 } else { 0 }, 2);
            }
        }
    }

    /// Packs `bytes` with every letter as it is, and what repeats the 256 bytes before as that.
    pub fn pack(bytes: &[u8]) -> Vec<u8> {
        let mut to = Writes::default();
        to.put(1, 3);
        if bytes.len() == CHUNK {
            to.put(1, 1);
        } else {
            to.put(0, 1);
            to.put(bytes.len() as u32, 16);
        }
        // Slot 16 has the distances from 256 on, by seven bits, and slot 0 the last one again.
        let far = LETTERS + 16 * 8 + 7;
        let again = LETTERS + 7;
        let is_used = |symbol: usize| symbol < LETTERS || symbol == far || symbol == again;
        let main: Vec<bool> = (0..MAIN).map(is_used).collect();
        to.lengths(&main[..LETTERS]);
        to.lengths(&main[LETTERS..]);
        // The one length there is: 16 bytes.
        let long: Vec<bool> = (0..LENGTHS).map(|len| len == 7).collect();
        to.lengths(&long);
        let symbol = |symbol: usize| match symbol {
            _ if symbol == again => LETTERS as u32,
            _ if symbol == far => LETTERS as u32 + 1,
            letter => letter as u32,
        };
        let (mut at, mut is_known) = (0, false);
        while at < bytes.len() {
            let is_repeated = at >= 256
                && at + 16 <= bytes.len()
                && bytes[at..at + 16] == bytes[at - 256..at - 240];
            if !is_repeated {
                to.put(symbol(bytes[at].into()), 9);
                at += 1;
                continue;
            }
            if is_known {
                to.put(symbol(again), 9);
                to.put(0, 9);
            } else {
                to.put(symbol(far), 9);
                to.put(0, 9);
                to.put(2, 7);
                is_known = true;
            }
            at += 16;
        }
        to.end()
    }

    #[test]
    fn w_fr4_what_was_packed_is_unpacked() {
        let letters: Vec<u8> = (0..=255u8).filter(|letter| *letter != CALL).collect();
        for len in [1, 255, 256, 300, 5000, CHUNK] {
            let bytes: Vec<u8> = (0..len)
                .map(|at| letters[(at % 256 * 7 + at / 3000) % letters.len()])
                .collect();
            let packed = pack(&bytes);
            assert_eq!(unpack(&packed, len).as_deref(), Some(&bytes[..]), "{len}");
            assert!(len < 5000 || packed.len() < len / 2);
            // What is cut off stands for nothing.
            assert_eq!(unpack(&packed[..packed.len() / 2], len), None);
        }
    }

    #[test]
    fn w_fr4_bytes_that_were_not_packed_come_as_they_are() {
        let mut to = Writes::default();
        to.put(3, 3);
        to.put(0, 1);
        to.put(3, 16);
        let mut packed = to.end();
        for _ in 0..3 {
            packed.extend(1u32.to_le_bytes());
        }
        packed.extend(b"abc\0");
        assert_eq!(unpack(&packed, 3).unwrap(), b"abc");
        // A block that is longer than what is left.
        assert_eq!(unpack(&packed, 2), None);
    }

    #[test]
    fn w_fr4_a_call_goes_where_it_went_before_it_was_packed() {
        let mut code = vec![0; 40];
        code[8] = CALL;
        code[9..13].copy_from_slice(&1000i32.to_le_bytes());
        // Too near the end to be changed.
        code[31] = CALL;
        undo_calls(&mut code);
        assert_eq!(code[9..13], 992i32.to_le_bytes());
        assert_eq!(code[32..36], [0; 4]);
    }

    #[test]
    fn w_fr4_each_slot_begins_where_the_one_before_ends() {
        let mut next = 0;
        for number in 0..30 {
            let (first, bits) = slot(number);
            assert_eq!(first, next);
            next = first + (1 << bits);
        }
        assert_eq!(next, CHUNK);
    }
}
