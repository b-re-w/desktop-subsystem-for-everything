//! Reads the squashfs of a system into the disk made of it: version 4, compressed with zstd or xz, as
//! the images DSL pins are. Either all of it now ([`read`]), or its names and where each file's data
//! is, for a disk that is filled as it is read ([`lay`]).

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Seek, Write};
use std::ops::Range;

use dsx_files::bytes::Bytes;
use ruzstd::decoding::FrameDecoder;

use super::erofs::{show, About, Kind, Writer};
use super::wrong;

const MAGIC: u64 = 0x7371_7368;
/// How the blocks are compressed, as the image says it.
const XZ: u64 = 4;
const ZSTD: u64 = 6;
/// How long the superblock is.
const SUPERBLOCK: usize = 96;
/// The most a block of the image's own tables holds.
const TABLE_BLOCK: usize = 8192;
/// No table, and no fragment.
const NONE: u64 = u32::MAX as u64;
const NO_TABLE: u64 = u64::MAX;
/// How many blocks of files' ends are kept: files next to each other have theirs in one block.
const KEPT: usize = 8;
/// Deeper than any folder of a system.
const DEEPEST: usize = 128;

fn number(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |all, byte| all << 8 | u64::from(*byte))
}

fn broken() -> io::Error {
    wrong("the squashfs is broken")
}

/// Fields of the image, read one after the other.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn bytes(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length).ok_or_else(broken)?;
        self.0 = rest;
        Ok(taken)
    }

    fn u16(&mut self) -> io::Result<u64> {
        Ok(number(self.bytes(2)?))
    }

    fn u32(&mut self) -> io::Result<u64> {
        Ok(number(self.bytes(4)?))
    }

    fn u64(&mut self) -> io::Result<u64> {
        Ok(number(self.bytes(8)?))
    }
}

/// A table of the image: blocks one after the other, each pointed to by its place in the image.
#[derive(Default)]
struct Table {
    bytes: Vec<u8>,
    /// Where each block begins in `bytes`, by its place from the table's start in the image.
    starts: BTreeMap<u64, usize>,
}

impl Table {
    fn at(&self, block: u64, offset: u64) -> io::Result<Fields<'_>> {
        let start = *self.starts.get(&block).ok_or_else(broken)?;
        let bytes = self.bytes.get(start + offset as usize..);
        bytes.map(Fields).ok_or_else(broken)
    }
}

/// What unpacks a block.
pub(super) struct Unpacker {
    how: u64,
    zstd: FrameDecoder,
}

impl Unpacker {
    fn new(how: u64) -> Self {
        Self {
            how,
            zstd: FrameDecoder::new(),
        }
    }

    /// What `bytes` hold, at most `most`.
    fn unpack(&mut self, bytes: &[u8], most: usize) -> io::Result<Vec<u8>> {
        let why = |error: &dyn std::fmt::Display| wrong(format!("the squashfs is broken: {error}"));
        if self.how == XZ {
            let mut whole = Vec::with_capacity(most);
            lzma_rust2::XzReader::new(bytes, false)
                .take(most as u64 + 1)
                .read_to_end(&mut whole)
                .map_err(|error| why(&error))?;
            return match whole.len() <= most {
                true => Ok(whole),
                false => Err(broken()),
            };
        }
        let mut whole = vec![0; most];
        let length = (self.zstd.decode_all(bytes, &mut whole)).map_err(|error| why(&error))?;
        whole.truncate(length);
        Ok(whole)
    }
}

/// The image in `file`, from `begin`.
struct Source<'a> {
    file: &'a dyn Bytes,
    begin: u64,
    unpacker: Unpacker,
}

impl Source<'_> {
    fn read(&mut self, at: u64, length: usize) -> io::Result<Vec<u8>> {
        let at = self.begin.checked_add(at).ok_or_else(broken)?;
        self.file.take(at, length)
    }

    /// The `stored` bytes at `at`, which hold at most `most` when they are not `plain`.
    fn block(&mut self, at: u64, stored: usize, plain: bool, most: usize) -> io::Result<Vec<u8>> {
        if stored > most {
            return Err(broken());
        }
        let bytes = self.read(at, stored)?;
        if plain {
            return Ok(bytes);
        }
        self.unpacker.unpack(&bytes, most)
    }

    /// The table between two places of the image.
    fn table(&mut self, from: u64, to: u64) -> io::Result<Table> {
        let mut table = Table::default();
        let mut at = from;
        while at < to {
            let header = number(&self.read(at, 2)?);
            let stored = (header & 0x7fff) as usize;
            let bytes = self.block(at + 2, stored, header & 0x8000 != 0, TABLE_BLOCK)?;
            table.starts.insert(at - from, table.bytes.len());
            table.bytes.extend(bytes);
            at += 2 + stored as u64;
        }
        Ok(table)
    }

    /// A list of `count` items of `size` bytes, whose blocks are at the places listed at `index`.
    fn list(&mut self, index: u64, count: usize, size: usize) -> io::Result<Vec<u8>> {
        let length = count.checked_mul(size).filter(|length| *length < 1 << 30);
        let length = length.ok_or_else(broken)?;
        let places = self.read(index, length.div_ceil(TABLE_BLOCK) * 8)?;
        let mut bytes = Vec::new();
        for place in places.chunks(8).map(number) {
            let header = number(&self.read(place, 2)?);
            let (stored, plain) = ((header & 0x7fff) as usize, header & 0x8000 != 0);
            bytes.extend(self.block(place + 2, stored, plain, TABLE_BLOCK)?);
        }
        if bytes.len() < length {
            return Err(broken());
        }
        Ok(bytes)
    }
}

/// The ends of files, which several files have in one block.
#[derive(Default)]
struct Ends {
    /// The place and the length word of each block.
    blocks: Vec<(u64, u64)>,
    kept: VecDeque<(u64, Vec<u8>)>,
}

struct Tables {
    block: usize,
    inodes: Table,
    folders: Table,
    owners: Vec<u32>,
    attributes: Table,
    /// Where each set of attributes begins in the table, and how many it has.
    sets: Vec<(u64, u64)>,
}

/// Where the image that begins with `superblock` has all that is no file's data: its tables, which are at its end.
pub fn tables(superblock: &[u8]) -> io::Result<Range<u64>> {
    let mut fields = Fields(superblock);
    let magic = fields.u32()?;
    fields.bytes(36)?;
    let used = fields.u64()?;
    // Of the owners, the attributes, the inodes, the folders and the ends of files.
    let mut first = used;
    for _ in 0..5 {
        first = first.min(fields.u64()?);
    }
    // Before the list of the owners' blocks, and of the others, are the blocks themselves, and the first
    // table of an image is the inodes'.
    if magic != MAGIC || first < SUPERBLOCK as u64 {
        return Err(broken());
    }
    Ok(first..used)
}

/// The data of the files of an image.
pub(super) struct Contents {
    pub(super) files: Vec<Data>,
    /// The place and the length word of each block of files' ends.
    pub(super) ends: Vec<(u64, u64)>,
    /// How much a block holds.
    pub(super) whole: usize,
    how: u64,
}

impl Contents {
    pub(super) fn unpacker(&self) -> Unpacker {
        Unpacker::new(self.how)
    }

    /// What the `stored` bytes of a block with this length word hold.
    pub(super) fn unpack(
        &self,
        unpacker: &mut Unpacker,
        stored: Vec<u8>,
        word: u64,
    ) -> io::Result<Vec<u8>> {
        match word >> 24 & 1 != 0 {
            true => Ok(stored),
            false => unpacker.unpack(&stored, self.whole),
        }
    }
}

/// How many bytes a block with this length word has in the image: 0 for a hole.
pub(super) fn stored(word: u64) -> u64 {
    word & 0xff_ffff
}

/// Adds every file of the squashfs that begins at `begin` in `file` to `image`.
pub fn read<W: Write + Seek>(
    file: &dyn Bytes,
    begin: u64,
    image: &mut Writer<W>,
) -> io::Result<()> {
    walk(file, begin, image, None).map(drop)
}

/// Hears the path of each file, and its number, or the path that it is another name of.
pub(super) type Named<'a> = &'a mut dyn FnMut(&[u8], Result<u64, &[u8]>);

/// Adds every file of the squashfs in `file` to `image`, each with its data to come later
/// ([`Kind::Later`]) and known by its place in what this gives.
pub(super) fn lay<W: Write + Seek>(
    file: &dyn Bytes,
    image: &mut Writer<W>,
    named: Named<'_>,
) -> io::Result<Contents> {
    walk(file, 0, image, Some((Vec::new(), named)))
}

fn walk<'a, W: Write + Seek>(
    file: &'a dyn Bytes,
    begin: u64,
    image: &mut Writer<W>,
    later: Option<(Vec<Data>, Named<'a>)>,
) -> io::Result<Contents> {
    let mut source = Source {
        file,
        begin,
        unpacker: Unpacker::new(ZSTD),
    };
    let superblock = source.read(0, SUPERBLOCK)?;
    let mut fields = Fields(&superblock);
    let magic = fields.u32()?;
    let _files = fields.u32()?;
    let _time = fields.u32()?;
    let block = fields.u32()? as usize;
    let fragments = fields.u32()? as usize;
    let compression = fields.u16()?;
    let _log = fields.u16()?;
    let _flags = fields.u16()?;
    let owners = fields.u16()? as usize;
    let version = fields.u32()?;
    let root = fields.u64()?;
    let _used = fields.u64()?;
    let owner_index = fields.u64()?;
    let attribute_index = fields.u64()?;
    let inodes = fields.u64()?;
    let folders = fields.u64()?;
    let fragment_index = fields.u64()?;
    if magic != MAGIC || version != 4 || !(4096..=1 << 20).contains(&block) {
        return Err(wrong("the image has no squashfs of version 4"));
    }
    if !matches!(compression, XZ | ZSTD) {
        return Err(wrong(format!(
            "the squashfs is compressed in a way DSL does not know ({compression})"
        )));
    }
    source.unpacker = Unpacker::new(compression);
    let mut ends = Ends::default();
    if fragments > 0 {
        let list = source.list(fragment_index, fragments, 16)?;
        ends.blocks = list
            .chunks_exact(16)
            .take(fragments)
            .map(|entry| (number(&entry[..8]), number(&entry[8..12])))
            .collect();
    }
    // The folders' table ends where the next one's first block begins.
    let after_folders = match fragments {
        0 => source.read(owner_index, 8)?,
        _ => source.read(fragment_index, 8)?,
    };
    let list = source.list(owner_index, owners, 4)?;
    let mut tables = Tables {
        block,
        inodes: source.table(inodes, folders)?,
        folders: source.table(folders, number(&after_folders))?,
        owners: list.chunks_exact(4).map(|id| number(id) as u32).collect(),
        attributes: Table::default(),
        sets: Vec::new(),
    };
    if attribute_index != NO_TABLE {
        let header = source.read(attribute_index, 16)?;
        let start = number(&header[..8]);
        let count = number(&header[8..12]) as usize;
        if count > 0 {
            let first = number(&source.read(attribute_index + 16, 8)?);
            tables.attributes = source.table(start, first)?;
            let list = source.list(attribute_index + 16, count, 16)?;
            tables.sets = list
                .chunks_exact(16)
                .map(|entry| (number(&entry[..8]), number(&entry[8..12])))
                .collect();
        }
    }
    let mut walk = Walk {
        source,
        tables,
        ends,
        named: BTreeMap::new(),
        later,
    };
    walk.add(root >> 16, root & 0xffff, &mut Vec::new(), 0, image)?;
    Ok(Contents {
        files: walk.later.map(|(files, _)| files).unwrap_or_default(),
        ends: walk.ends.blocks,
        whole: block,
        how: compression,
    })
}

struct Walk<'a> {
    source: Source<'a>,
    tables: Tables,
    ends: Ends,
    /// The first path of each file that has several, by its number.
    named: BTreeMap<u64, Vec<u8>>,
    /// The files whose data is not read now, when none is, and who hears of them.
    later: Option<(Vec<Data>, Named<'a>)>,
}

/// A file's data: where it begins, the length word of each block, and its end.
pub(super) struct Data {
    pub(super) place: u64,
    pub(super) size: u64,
    pub(super) blocks: Vec<u64>,
    /// The block of files' ends that has its own, and where there.
    pub(super) end: Option<(u64, u64)>,
}

impl Walk<'_> {
    /// Adds the file of the inode at this place, and, for a folder, all that is below it.
    fn add<W: Write + Seek>(
        &mut self,
        block: u64,
        offset: u64,
        path: &mut Vec<u8>,
        depth: usize,
        image: &mut Writer<W>,
    ) -> io::Result<()> {
        if depth > DEEPEST {
            return Err(broken());
        }
        let mut fields = self.tables.inodes.at(block, offset)?;
        let kind = fields.u16()?;
        let mode = fields.u16()? as u16;
        let (uid, gid) = (fields.u16()? as usize, fields.u16()? as usize);
        let owner = |index: usize| self.tables.owners.get(index).copied().ok_or_else(broken);
        let mut about = About {
            mode,
            uid: owner(uid)?,
            gid: owner(gid)?,
            seconds: fields.u32()?,
            ..About::default()
        };
        let own = fields.u32()?;
        // The kinds after the seventh are the first seven with more in them.
        let long = kind > 7;
        let mut names = 1;
        match if long { kind - 7 } else { kind } {
            1 => {
                let (size, start, from, set);
                if long {
                    let _names = fields.u32()?;
                    size = fields.u32()?;
                    start = fields.u32()?;
                    let _parent = fields.u32()?;
                    let _indexes = fields.u16()?;
                    from = fields.u16()?;
                    set = fields.u32()?;
                } else {
                    start = fields.u32()?;
                    let _names = fields.u32()?;
                    size = fields.u16()?;
                    from = fields.u16()?;
                    set = NONE;
                }
                about.attributes = self.tables.attributes(set)?;
                image.add(path, about, Kind::Folder)?;
                for (name, block, offset) in self.tables.listing(start, from, size)? {
                    let length = path.len();
                    if !path.is_empty() {
                        path.push(b'/');
                    }
                    path.extend(name);
                    self.add(block, offset, path, depth + 1, image)?;
                    path.truncate(length);
                }
            }
            2 => {
                let (place, size, end, end_at, set);
                if long {
                    place = fields.u64()?;
                    size = fields.u64()?;
                    let _holes = fields.u64()?;
                    names = fields.u32()?;
                    end = fields.u32()?;
                    end_at = fields.u32()?;
                    set = fields.u32()?;
                } else {
                    place = fields.u32()?;
                    end = fields.u32()?;
                    end_at = fields.u32()?;
                    size = fields.u32()?;
                    set = NONE;
                }
                about.attributes = self.tables.attributes(set)?;
                let whole = self.tables.block as u64;
                let count = match end {
                    NONE => size.div_ceil(whole),
                    _ => size / whole,
                };
                let blocks = fields.bytes(usize::try_from(count * 4).map_err(|_| broken())?)?;
                let data = Data {
                    place,
                    size,
                    blocks: blocks.chunks(4).map(number).collect(),
                    end: (end != NONE).then_some((end, end_at)),
                };
                if names > 1 {
                    if let Some(first) = self.named.get(&own) {
                        if let Some((_, named)) = &mut self.later {
                            named(path, Err(first));
                        }
                        return image.add(path, about, Kind::Same(first));
                    }
                    self.named.insert(own, path.clone());
                }
                if let Some((later, named)) = &mut self.later {
                    named(path, Ok(later.len() as u64));
                    let kind = Kind::Later {
                        size: data.size,
                        file: later.len() as u64,
                    };
                    later.push(data);
                    return image.add(path, about, kind);
                }
                let mut data = Reading {
                    walk: (&mut self.source, &mut self.ends),
                    whole: self.tables.block,
                    left: data.size,
                    data,
                    next: 0,
                    now: io::Cursor::new(Vec::new()),
                };
                let size = data.left;
                let kind = Kind::File {
                    size,
                    data: &mut data,
                };
                image.add(path, about, kind)?;
            }
            3 => {
                let _names = fields.u32()?;
                let length = fields.u32()? as usize;
                let target = fields.bytes(length)?.to_vec();
                let set = if long { fields.u32()? } else { NONE };
                about.attributes = self.tables.attributes(set)?;
                image.add(path, about, Kind::Link(&target))?;
            }
            kind @ (4 | 5) => {
                let _names = fields.u32()?;
                let device = fields.u32()? as u32;
                let set = if long { fields.u32()? } else { NONE };
                about.attributes = self.tables.attributes(set)?;
                let major = (device >> 8) & 0xfff;
                let minor = (device & 0xff) | ((device >> 12) & 0xf_ff00);
                image.add(
                    path,
                    about,
                    match kind {
                        4 => Kind::Block(major, minor),
                        _ => Kind::Character(major, minor),
                    },
                )?;
            }
            kind @ (6 | 7) => {
                let _names = fields.u32()?;
                let set = if long { fields.u32()? } else { NONE };
                about.attributes = self.tables.attributes(set)?;
                image.add(
                    path,
                    about,
                    match kind {
                        6 => Kind::Pipe,
                        _ => Kind::Socket,
                    },
                )?;
            }
            _ => return Err(wrong(format!("{} is of no known kind", show(path)))),
        }
        Ok(())
    }
}

impl Tables {
    /// What is in a folder: each name, and where its inode is.
    fn listing(&self, block: u64, offset: u64, size: u64) -> io::Result<Vec<(Vec<u8>, u64, u64)>> {
        let mut all = Vec::new();
        // The size counts the two names every folder has, which are not in the list.
        let Some(size) = size.checked_sub(3).filter(|size| *size > 0) else {
            return Ok(all);
        };
        let mut fields = self.folders.at(block, offset)?;
        fields = Fields(fields.bytes(size as usize)?);
        while !fields.0.is_empty() {
            let count = fields.u32()? + 1;
            let start = fields.u32()?;
            let _number = fields.u32()?;
            for _ in 0..count {
                let offset = fields.u16()?;
                let _number = fields.u16()?;
                let _kind = fields.u16()?;
                let length = fields.u16()? as usize + 1;
                all.push((fields.bytes(length)?.to_vec(), start, offset));
            }
        }
        Ok(all)
    }

    fn attributes(&self, set: u64) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
        if set == NONE {
            return Ok(Vec::new());
        }
        let (place, count) = *self.sets.get(set as usize).ok_or_else(broken)?;
        let mut fields = self.attributes.at(place >> 16, place & 0xffff)?;
        (0..count)
            .map(|_| {
                let kind = fields.u16()?;
                let length = fields.u16()? as usize;
                let start: &[u8] = match kind & 0xff {
                    0 => b"user.",
                    1 => b"trusted.",
                    2 => b"security.",
                    _ => return Err(broken()),
                };
                let name = [start, fields.bytes(length)?].concat();
                let length = fields.u32()? as usize;
                let mut value = fields.bytes(length)?;
                // A value that several files have is in one place, which this one says.
                if kind & 0x100 != 0 {
                    let place = number(value);
                    let mut there = self.attributes.at(place >> 16, place & 0xffff)?;
                    let length = there.u32()? as usize;
                    value = there.bytes(length)?;
                }
                Ok((name, value.to_vec()))
            })
            .collect()
    }
}

/// Reads a file's data, a block at a time.
struct Reading<'a, 'b> {
    walk: (&'a mut Source<'b>, &'a mut Ends),
    whole: usize,
    left: u64,
    data: Data,
    next: usize,
    now: io::Cursor<Vec<u8>>,
}

impl Reading<'_, '_> {
    fn next_block(&mut self) -> io::Result<Vec<u8>> {
        let (source, ends) = &mut self.walk;
        let length = self.left.min(self.whole as u64) as usize;
        if let Some(&word) = self.data.blocks.get(self.next) {
            self.next += 1;
            let stored = stored(word) as usize;
            // A hole.
            if stored == 0 {
                return Ok(vec![0; length]);
            }
            let block = source.block(self.data.place, stored, word >> 24 & 1 != 0, self.whole)?;
            self.data.place += stored as u64;
            return match block.len() == length {
                true => Ok(block),
                false => Err(broken()),
            };
        }
        let (end, at) = self.data.end.ok_or_else(broken)?;
        if !ends.kept.iter().any(|(number, _)| *number == end) {
            let (place, word) = *ends.blocks.get(end as usize).ok_or_else(broken)?;
            let stored = (word & 0xff_ffff) as usize;
            let block = source.block(place, stored, word >> 24 & 1 != 0, self.whole)?;
            ends.kept.truncate(KEPT - 1);
            ends.kept.push_front((end, block));
        }
        let kept = ends.kept.iter().find(|(number, _)| *number == end);
        let block = &kept.ok_or_else(broken)?.1;
        let own = block.get(at as usize..).and_then(|own| own.get(..length));
        own.map(<[u8]>::to_vec).ok_or_else(broken)
    }
}

impl Read for Reading<'_, '_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.now.position() == self.now.get_ref().len() as u64 && self.left > 0 {
            let block = self.next_block()?;
            self.left -= block.len() as u64;
            self.now = io::Cursor::new(block);
        }
        self.now.read(into)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::erofs::read::all;
    use super::*;
    use std::io::Cursor;

    /// A table's block that is not compressed.
    fn table(bytes: &[u8]) -> Vec<u8> {
        [&(bytes.len() as u16 | 0x8000).to_le_bytes()[..], bytes].concat()
    }

    fn put(bytes: &mut Vec<u8>, fields: &[(u64, usize)]) {
        for (value, size) in fields {
            bytes.extend(&value.to_le_bytes()[..*size]);
        }
    }

    /// An image with a file of a whole block and an end, a second name of it, and a link, made by
    /// hand from the format's description.
    pub(crate) fn sample() -> (Vec<u8>, Vec<u8>) {
        sample_of(false)
    }

    fn xz(bytes: &[u8]) -> Vec<u8> {
        let options = lzma_rust2::XzOptions::with_preset(1);
        let mut writer = lzma_rust2::XzWriter::new(Vec::new(), options).unwrap();
        writer.write_all(bytes).unwrap();
        writer.finish().unwrap()
    }

    /// The same, or one whose files and inodes are compressed with xz, as Ubuntu's are.
    pub(crate) fn sample_of(compressed: bool) -> (Vec<u8>, Vec<u8>) {
        // The bytes of a block, and its length word.
        let block = |bytes: &[u8]| match compressed {
            true => {
                let bytes = xz(bytes);
                let length = bytes.len() as u64;
                (bytes, length)
            }
            false => (bytes.to_vec(), bytes.len() as u64 | 1 << 24),
        };
        let whole: Vec<u8> = (0..4096u32).map(|n| (n % 251) as u8).collect();
        let mut image = vec![0; 96];
        let data = image.len() as u64;
        let (first, first_word) = block(&whole);
        image.extend(first);
        let ends = image.len() as u64;
        let (last, last_word) = block(b"??the end");
        image.extend(last);

        let mut inodes = Vec::new();
        // The file, of the long kind, with attributes and two names.
        put(
            &mut inodes,
            &[(9, 2), (0o4755, 2), (1, 2), (0, 2), (7, 4), (2, 4)],
        );
        put(
            &mut inodes,
            &[(data, 8), (4103, 8), (0, 8), (2, 4), (0, 4), (2, 4), (0, 4)],
        );
        put(&mut inodes, &[(first_word, 4)]);
        let link = inodes.len() as u64;
        put(
            &mut inodes,
            &[
                (3, 2),
                (0o777, 2),
                (0, 2),
                (0, 2),
                (7, 4),
                (3, 4),
                (1, 4),
                (3, 4),
            ],
        );
        inodes.extend(b"usr");
        let mut folder = Vec::new();
        put(&mut folder, &[(2, 4), (0, 4), (1, 4)]);
        for (name, offset, kind) in [(b"a", 0, 2), (b"b", 0, 2), (b"c", link, 3)] {
            put(&mut folder, &[(offset, 2), (0, 2), (kind, 2), (0, 2)]);
            folder.extend(name);
        }
        let root = inodes.len() as u64;
        let size = folder.len() as u64 + 3;
        put(
            &mut inodes,
            &[(1, 2), (0o755, 2), (0, 2), (0, 2), (7, 4), (1, 4)],
        );
        put(&mut inodes, &[(0, 4), (2, 4), (size, 2), (0, 2), (4, 4)]);

        let mut attributes = Vec::new();
        put(&mut attributes, &[(2, 2), (10, 2)]);
        attributes.extend(b"capability");
        put(&mut attributes, &[(3, 4)]);
        attributes.extend(b"\x01\x02\x03");

        let mut add = |bytes: Vec<u8>| {
            let at = image.len() as u64;
            image.extend(bytes);
            at
        };
        let packed = xz(&inodes);
        let inode_at = add(match compressed {
            true => [&(packed.len() as u16).to_le_bytes()[..], &packed].concat(),
            false => table(&inodes),
        });
        let folder_at = add(table(&folder));
        let mut entry = Vec::new();
        put(&mut entry, &[(ends, 8), (last_word, 4), (0, 4)]);
        let entry_at = add(table(&entry));
        let end_index = add(entry_at.to_le_bytes().to_vec());
        let owners_at = add(table(&[0, 0, 0, 0, 0xe8, 3, 0, 0]));
        let owner_index = add(owners_at.to_le_bytes().to_vec());
        let attribute_at = add(table(&attributes));
        let mut set = Vec::new();
        put(&mut set, &[(0, 8), (1, 4), (21, 4)]);
        let set_at = add(table(&set));
        let mut index = Vec::new();
        put(
            &mut index,
            &[(attribute_at, 8), (1, 4), (0, 4), (set_at, 8)],
        );
        let attribute_index = add(index);
        let used = image.len() as u64;
        let mut superblock = Vec::new();
        put(
            &mut superblock,
            &[(MAGIC, 4), (3, 4), (7, 4), (4096, 4), (1, 4)],
        );
        put(
            &mut superblock,
            &[
                (if compressed { XZ } else { ZSTD }, 2),
                (12, 2),
                (0, 2),
                (2, 2),
                (4, 4),
            ],
        );
        put(&mut superblock, &[(root, 8), (used, 8), (owner_index, 8)]);
        put(&mut superblock, &[(attribute_index, 8), (inode_at, 8)]);
        put(
            &mut superblock,
            &[(folder_at, 8), (end_index, 8), (NO_TABLE, 8)],
        );
        image[..96].copy_from_slice(&superblock);
        (image, [&whole[..], b"the end"].concat())
    }

    /// An image of these files, whose paths are in the order that a squashfs has them. Nothing is compressed.
    pub(crate) fn of_files(files: &[(&str, &[u8])]) -> Vec<u8> {
        #[derive(Default)]
        struct Made {
            data: Vec<u8>,
            inodes: Vec<u8>,
            folders: Vec<u8>,
            count: u64,
        }

        /// Adds a folder with these, and gives where its inode is.
        fn folder(made: &mut Made, files: &[(&str, &[u8])]) -> u64 {
            let mut entries = Vec::new();
            for all in files.chunk_by(|one, next| {
                let first = |path: &str| path.split_once('/').map(|(first, _)| first.to_owned());
                first(one.0).is_some() && first(one.0) == first(next.0)
            }) {
                let (name, inode, kind) = match all[0].0.split_once('/') {
                    Some((name, _)) => {
                        let inside: Vec<_> = (all.iter())
                            .map(|(path, data)| (&path[name.len() + 1..], *data))
                            .collect();
                        (name, folder(made, &inside), 1)
                    }
                    None => (all[0].0, file(made, all[0].1), 2),
                };
                entries.push((name, inode, kind));
            }
            let from = made.folders.len() as u64;
            put(
                &mut made.folders,
                &[(entries.len() as u64 - 1, 4), (0, 4), (1, 4)],
            );
            for (name, inode, kind) in entries {
                let length = name.len() as u64 - 1;
                put(
                    &mut made.folders,
                    &[(inode, 2), (0, 2), (kind, 2), (length, 2)],
                );
                made.folders.extend(name.as_bytes());
            }
            let size = made.folders.len() as u64 - from + 3;
            let at = begin(made, 1, 0o755);
            put(
                &mut made.inodes,
                &[(0, 4), (2, 4), (size, 2), (from, 2), (1, 4)],
            );
            at
        }

        fn begin(made: &mut Made, kind: u64, mode: u64) -> u64 {
            let at = made.inodes.len() as u64;
            made.count += 1;
            let number = made.count;
            put(
                &mut made.inodes,
                &[(kind, 2), (mode, 2), (0, 2), (0, 2), (7, 4), (number, 4)],
            );
            at
        }

        fn file(made: &mut Made, data: &[u8]) -> u64 {
            let at = begin(made, 2, 0o644);
            let place = 96 + made.data.len() as u64;
            made.data.extend(data);
            put(
                &mut made.inodes,
                &[(place, 4), (NONE, 4), (0, 4), (data.len() as u64, 4)],
            );
            for block in data.chunks(4096) {
                put(&mut made.inodes, &[(block.len() as u64 | 1 << 24, 4)]);
            }
            at
        }

        let mut made = Made::default();
        let root = folder(&mut made, files);
        assert!(made.inodes.len() < 8192 && made.folders.len() < 8192);
        let mut image = vec![0; 96];
        image.extend(&made.data);
        let mut add = |bytes: Vec<u8>| {
            let at = image.len() as u64;
            image.extend(bytes);
            at
        };
        let inode_at = add(table(&made.inodes));
        let folder_at = add(table(&made.folders));
        let owners_at = add(table(&[0; 4]));
        let owner_index = add(owners_at.to_le_bytes().to_vec());
        let used = image.len() as u64;
        let mut superblock = Vec::new();
        put(
            &mut superblock,
            &[(MAGIC, 4), (made.count, 4), (7, 4), (4096, 4), (0, 4)],
        );
        put(
            &mut superblock,
            &[(ZSTD, 2), (12, 2), (0, 2), (1, 2), (4, 4)],
        );
        put(&mut superblock, &[(root, 8), (used, 8), (owner_index, 8)]);
        put(&mut superblock, &[(NO_TABLE, 8), (inode_at, 8)]);
        put(
            &mut superblock,
            &[(folder_at, 8), (NO_TABLE, 8), (NO_TABLE, 8)],
        );
        image[..96].copy_from_slice(&superblock);
        image
    }

    #[test]
    fn l_fr2_a_live_systems_files_are_on_the_disk_as_they_are() {
        for compressed in [false, true] {
            let (squashfs, data) = sample_of(compressed);
            // It begins somewhere in the installer's image.
            let file = [&[9; 100][..], &squashfs].concat();
            let mut disk = Cursor::new(Vec::new());
            let mut image = Writer::new(&mut disk).unwrap();
            read(&file, 100, &mut image).unwrap();
            image.finish().unwrap();
            let files = all(&disk.into_inner());
            let file = &files["/a"];
            assert_eq!(file.data, data);
            assert_eq!((file.mode, file.uid, file.gid), (0o104_755, 1000, 0));
            assert_eq!((file.names, file.number), (2, files["/b"].number));
            assert_eq!(&file.attributes[16..29], b"capability\x01\x02\x03");
            assert_eq!(files["/c"].data, b"usr");
            assert_eq!(files.len(), 4);
        }
    }

    #[test]
    fn a_broken_squashfs_is_refused() {
        let (squashfs, _) = sample();
        for change in [0, 20, 96 + 4096 + 9 + 2] {
            let mut broken = squashfs.clone();
            broken[change] ^= 0xff;
            let mut disk = Cursor::new(Vec::new());
            let mut image = Writer::new(&mut disk).unwrap();
            assert!(read(&broken, 0, &mut image).is_err(), "{change}");
        }
    }
}
