//! The parts of a table in a file, each a list of rows of one length, so that a row is read where it is and nothing else.

use std::marker::PhantomData;
use std::ops::Range;
use std::sync::Arc;

/// All the bytes of the file, wherever they are: in memory, or a file that the host shows as memory.
pub type Source = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A row of a list, whose numbers are one behind the other.
pub trait Row: Sized {
    const LEN: usize;
    fn put(&self, into: &mut Vec<u8>);
    fn get(from: &mut Numbers<'_>) -> Self;
}

/// Reads one number behind the other.
pub struct Numbers<'a>(&'a [u8]);

impl Numbers<'_> {
    fn next<const LEN: usize>(&mut self) -> [u8; LEN] {
        let (now, rest) = self.0.split_at(LEN);
        self.0 = rest;
        now.try_into().unwrap_or([0; LEN])
    }

    pub fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.next())
    }

    pub fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.next())
    }

    pub fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.next())
    }
}

/// Puts numbers of any length one behind the other.
macro_rules! numbers {
    ($into:expr, $($number:expr),*) => { $( $into.extend($number.to_le_bytes()); )* };
}
pub(crate) use numbers;

impl Row for u8 {
    const LEN: usize = 1;

    fn put(&self, into: &mut Vec<u8>) {
        into.push(*self);
    }

    fn get(from: &mut Numbers<'_>) -> u8 {
        let [byte] = from.next();
        byte
    }
}

impl Row for u16 {
    const LEN: usize = 2;

    fn put(&self, into: &mut Vec<u8>) {
        numbers!(into, self);
    }

    fn get(from: &mut Numbers<'_>) -> u16 {
        from.u16()
    }
}

impl Row for u32 {
    const LEN: usize = 4;

    fn put(&self, into: &mut Vec<u8>) {
        numbers!(into, self);
    }

    fn get(from: &mut Numbers<'_>) -> u32 {
        from.u32()
    }
}

impl Row for u64 {
    const LEN: usize = 8;

    fn put(&self, into: &mut Vec<u8>) {
        numbers!(into, self);
    }

    fn get(from: &mut Numbers<'_>) -> u64 {
        from.u64()
    }
}

/// A list of rows in the file.
pub struct Rows<T> {
    source: Source,
    at: usize,
    count: usize,
    of: PhantomData<fn() -> T>,
}

impl<T: Row> Rows<T> {
    pub fn count(&self) -> usize {
        self.count
    }

    /// The bytes of the rows `rows`.
    pub fn bytes(&self, rows: Range<usize>) -> &[u8] {
        assert!(rows.start <= rows.end && rows.end <= self.count);
        let all = (*self.source).as_ref();
        &all[self.at + rows.start * T::LEN..self.at + rows.end * T::LEN]
    }

    pub fn get(&self, index: usize) -> T {
        T::get(&mut Numbers(self.bytes(index..index + 1)))
    }

    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        (0..self.count).map(|index| self.get(index))
    }

    /// The first of `rows` for which `is_before` does not hold, where it holds for all before that one.
    pub fn first_not(&self, rows: Range<usize>, is_before: impl Fn(T) -> bool) -> usize {
        let (mut from, mut to) = (rows.start, rows.end);
        while from < to {
            let middle = from + (to - from) / 2;
            match is_before(self.get(middle)) {
                true => from = middle + 1,
                false => to = middle,
            }
        }
        from
    }
}

/// Writes the lists of a file one behind the other, with where each is at the beginning.
pub struct Writer {
    head: Vec<u8>,
    room: usize,
    body: Vec<u8>,
}

impl Writer {
    /// A file that begins with `mark` and has `lists` lists.
    pub fn new(mark: &[u8; 8], lists: usize) -> Writer {
        Writer {
            head: mark.to_vec(),
            room: 16 + lists * 16,
            body: Vec::new(),
        }
    }

    pub fn list<T: Row>(&mut self, rows: impl IntoIterator<Item = T>) {
        let (at, mut count) = (self.room + self.body.len(), 0u64);
        for row in rows {
            row.put(&mut self.body);
            count += 1;
        }
        debug_assert_eq!(self.room + self.body.len() - at, count as usize * T::LEN);
        numbers!(self.head, at as u64, count);
    }

    pub fn done(self) -> Vec<u8> {
        let mut all = self.head;
        let len = (self.room + self.body.len()) as u64;
        all.splice(8..8, len.to_le_bytes());
        assert_eq!(all.len(), self.room);
        all.extend(self.body);
        all
    }
}

/// Reads where the lists of a file are.
pub struct Reader {
    source: Source,
    next: usize,
}

impl Reader {
    /// `None` for a file that does not begin with `mark` or is not whole.
    pub fn new(source: Source, mark: &[u8; 8]) -> Option<Reader> {
        let all = (*source).as_ref();
        let len = Numbers(all.get(8..16)?).u64();
        (all.starts_with(mark) && len == all.len() as u64).then_some(())?;
        Some(Reader { source, next: 16 })
    }

    pub fn list<T: Row>(&mut self) -> Option<Rows<T>> {
        let all = (*self.source).as_ref();
        let mut head = Numbers(all.get(self.next..self.next + 16)?);
        let [at, count] = [head.u64(), head.u64()].map(|number| usize::try_from(number).ok());
        let (at, count) = (at?, count?);
        let end = count.checked_mul(T::LEN)?.checked_add(at)?;
        (end <= all.len()).then_some(())?;
        self.next += 16;
        Some(Rows {
            source: self.source.clone(),
            at,
            count,
            of: PhantomData,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr8_a_file_of_lists_that_is_not_whole_is_refused() {
        let mut writer = Writer::new(b"for-test", 2);
        writer.list([7u32, 8, 9]);
        writer.list([1u64]);
        let file = writer.done();
        let read = |file: Vec<u8>| -> Option<(Vec<u32>, u64)> {
            let mut reader = Reader::new(Arc::new(file), b"for-test")?;
            let (first, second) = (reader.list::<u32>()?, reader.list::<u64>()?);
            assert_eq!(first.first_not(0..3, |it| it < 8), 1);
            let all = first.iter().collect();
            Some((all, second.get(0)))
        };
        assert_eq!(read(file.clone()), Some((vec![7, 8, 9], 1)));
        for len in 0..file.len() {
            assert_eq!(read(file[..len].to_vec()), None);
        }
        let mut other = file.clone();
        other[16 + 8] = 200;
        assert_eq!(read(other), None);
    }
}
