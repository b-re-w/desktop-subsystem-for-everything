//! Reads a tarball of a user space into the disk made of it: the form POSIX describes, with its
//! extended headers, and GNU's names of any length and large numbers.

use std::collections::BTreeMap;
use std::io::{self, Read, Seek, Write};

use super::erofs::{show, About, Kind, Writer};
use super::wrong;

const BLOCK: usize = 512;
/// The longest extended header taken: a path and some attributes.
const LONGEST: u64 = 1 << 20;

type Extra = BTreeMap<Vec<u8>, Vec<u8>>;

/// Adds every file of the tarball `from` to `image`.
pub fn read<W: Write + Seek>(from: &mut dyn Read, image: &mut Writer<W>) -> io::Result<()> {
    let mut everywhere = Extra::new();
    let mut extra = Extra::new();
    loop {
        let mut header = [0; BLOCK];
        from.read_exact(&mut header)?;
        if header.iter().all(|byte| *byte == 0) {
            return Ok(());
        }
        let sum: u64 = header
            .iter()
            .enumerate()
            .map(|(at, byte)| match at {
                148..=155 => u64::from(b' '),
                _ => u64::from(*byte),
            })
            .sum();
        if number(&header[148..156])? != sum {
            return Err(wrong(
                "the tarball is broken: a header's sum is not its own",
            ));
        }
        let mut size = number(&header[124..136])?;
        match header[156] {
            kind @ (b'x' | b'g') => {
                let records = records(&small(from, size)?)?;
                match kind {
                    b'g' => everywhere.extend(records),
                    _ => extra.extend(records),
                }
                continue;
            }
            kind @ (b'L' | b'K') => {
                let mut name = small(from, size)?;
                name.truncate(text(&name).len());
                let key = if kind == b'L' { "path" } else { "linkpath" };
                extra.insert(key.into(), name);
                continue;
            }
            _ => {}
        }
        let mut given = everywhere.clone();
        given.append(&mut extra);
        if let Some(whole) = given.get(&b"size"[..]) {
            size = decimal(whole)?;
        }
        let path = match given.get(&b"path"[..]) {
            Some(path) => path.clone(),
            // POSIX has the beginning of a long path in a field of its own.
            None if header[257..263] == *b"ustar\0" && header[345] != 0 => {
                [text(&header[345..500]), b"/", text(&header[..100])].concat()
            }
            None => text(&header[..100]).to_vec(),
        };
        let target = given
            .get(&b"linkpath"[..])
            .cloned()
            .unwrap_or_else(|| text(&header[157..257]).to_vec());
        let about = about(&header, &given, &path)?;
        let device = || -> io::Result<(u32, u32)> {
            Ok((
                number(&header[329..337])? as u32,
                number(&header[337..345])? as u32,
            ))
        };
        let mut data = from.take(size);
        let kind = match header[156] {
            b'0' | 0 | b'7' => Kind::File {
                size,
                data: &mut data,
            },
            b'1' => Kind::Same(&target),
            b'2' => Kind::Link(&target),
            b'3' => device().map(|(major, minor)| Kind::Character(major, minor))?,
            b'4' => device().map(|(major, minor)| Kind::Block(major, minor))?,
            b'5' => Kind::Folder,
            b'6' => Kind::Pipe,
            other => {
                return Err(wrong(format!(
                    "{} is a file of a kind DSL does not know ({})",
                    show(&path),
                    char::from(other)
                )))
            }
        };
        image.add(&path, about, kind)?;
        // What of the data nobody read, and what fills up its last block.
        io::copy(&mut data, &mut io::sink())?;
        skip(from, size)?;
    }
}

fn about(header: &[u8; BLOCK], given: &Extra, path: &[u8]) -> io::Result<About> {
    let mut about = About {
        mode: number(&header[100..108])? as u16 & 0o7777,
        uid: number(&header[108..116])? as u32,
        gid: number(&header[116..124])? as u32,
        seconds: number(&header[136..148])?,
        ..About::default()
    };
    for (key, value) in given {
        match key.as_slice() {
            b"uid" => about.uid = decimal(value)? as u32,
            b"gid" => about.gid = decimal(value)? as u32,
            b"mtime" => {
                let mut halves = value.splitn(2, |byte| *byte == b'.');
                about.seconds = decimal(halves.next().unwrap_or_default())?;
                let mut part = halves.next().unwrap_or_default().to_vec();
                part.resize(9, b'0');
                about.nanoseconds = decimal(&part)? as u32;
            }
            // The names are the publisher's, where the numbers are what the files have; a file's
            // other times are not kept on a disk nobody writes.
            b"path" | b"linkpath" | b"size" | b"uname" | b"gname" | b"atime" | b"ctime"
            | b"comment" => {}
            _ => match key.strip_prefix(b"SCHILY.xattr.") {
                Some(name) => about.attributes.push((name.to_vec(), value.clone())),
                None => {
                    return Err(wrong(format!(
                        "{} has something DSL does not know ({})",
                        show(path),
                        show(key)
                    )))
                }
            },
        }
    }
    Ok(about)
}

/// The records of an extended header: `<length> <key>=<value>` and the end of a line each, where
/// the value is any bytes.
fn records(mut bytes: &[u8]) -> io::Result<Extra> {
    let broken = || wrong("the tarball is broken: an extended header is none");
    let mut records = Extra::new();
    while !bytes.is_empty() {
        let space = bytes
            .iter()
            .position(|byte| *byte == b' ')
            .ok_or_else(broken)?;
        let length = decimal(&bytes[..space])? as usize;
        if length <= space + 1 || length > bytes.len() || bytes[length - 1] != b'\n' {
            return Err(broken());
        }
        let record = &bytes[space + 1..length - 1];
        let equals = record
            .iter()
            .position(|byte| *byte == b'=')
            .ok_or_else(broken)?;
        records.insert(record[..equals].to_vec(), record[equals + 1..].to_vec());
        bytes = &bytes[length..];
    }
    Ok(records)
}

/// The data of a header that describes the file after it.
fn small(from: &mut dyn Read, size: u64) -> io::Result<Vec<u8>> {
    if size > LONGEST {
        return Err(wrong("the tarball is broken: a header is too long"));
    }
    let mut bytes = vec![0; size as usize];
    from.read_exact(&mut bytes)?;
    skip(from, size)?;
    Ok(bytes)
}

/// Goes past what fills up the last block of `size` bytes.
fn skip(from: &mut dyn Read, size: u64) -> io::Result<()> {
    let rest = (size.next_multiple_of(BLOCK as u64) - size) as usize;
    from.read_exact(&mut [0; BLOCK][..rest])
}

fn text(field: &[u8]) -> &[u8] {
    let end = field.iter().position(|byte| *byte == 0);
    &field[..end.unwrap_or(field.len())]
}

/// A number of a header: octal digits, or, for a large one, its bytes after a set first bit.
fn number(field: &[u8]) -> io::Result<u64> {
    if field[0] & 0x80 != 0 {
        if field[0] != 0x80 || field.iter().rev().skip(8).any(|byte| byte & 0x7f != 0) {
            return Err(wrong("the tarball is broken: a number is out of range"));
        }
        return Ok(field
            .iter()
            .skip(1)
            .fold(0, |all, byte| all << 8 | u64::from(*byte)));
    }
    let digits = text(field).trim_ascii();
    digits.iter().try_fold(0u64, |all, digit| match digit {
        b'0'..=b'7' => Ok(all << 3 | u64::from(digit - b'0')),
        _ => Err(wrong("the tarball is broken: a number is none")),
    })
}

fn decimal(text: &[u8]) -> io::Result<u64> {
    std::str::from_utf8(text)
        .ok()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| wrong("the tarball is broken: a number is none"))
}

#[cfg(test)]
mod tests {
    use super::super::erofs::read::all;
    use super::*;
    use std::io::Cursor;

    /// One file as a tarball has it.
    fn entry(name: &str, kind: u8, link: &str, data: &[u8]) -> Vec<u8> {
        let mut header = [0u8; BLOCK];
        let mut put =
            |at: usize, text: &str| header[at..at + text.len()].copy_from_slice(text.as_bytes());
        put(0, name);
        put(100, "0000755\0");
        put(108, "0000001\0");
        put(116, "0000002\0");
        put(124, &format!("{:011o}\0", data.len()));
        put(136, "00000001750\0");
        put(148, "        ");
        put(157, link);
        put(257, "ustar\0");
        put(263, "00");
        put(329, "0000005\0");
        put(337, "0000001\0");
        header[156] = kind;
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut bytes = header.to_vec();
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(BLOCK), 0);
        bytes
    }

    fn record(key: &str, value: &[u8]) -> Vec<u8> {
        let rest = key.len() + value.len() + 3;
        let length = (1..)
            .map(|digits| rest + digits)
            .find(|n| n.to_string().len() + rest == *n);
        [
            format!("{} {key}=", length.unwrap()).as_bytes(),
            value,
            b"\n",
        ]
        .concat()
    }

    fn unpack(tarball: &[u8]) -> io::Result<Vec<u8>> {
        let mut disk = Cursor::new(Vec::new());
        let mut image = Writer::new(&mut disk)?;
        read(&mut &tarball[..], &mut image)?;
        image.finish()?;
        Ok(disk.into_inner())
    }

    #[test]
    fn l_fr2_a_tarballs_files_are_on_the_disk_as_they_are() {
        let long = format!("usr/{}/file", "x".repeat(120));
        let extra = [
            record("path", long.as_bytes()),
            record("mtime", b"1700000000.25"),
            // Any bytes, the end of a line too.
            record("SCHILY.xattr.security.capability", b"\x01\n\x00="),
        ]
        .concat();
        let tarball = [
            entry("./", b'5', "", b""),
            entry("@PaxHeader", b'x', "", &extra),
            entry("usr/x", b'0', "", b"some data"),
            entry("dev/console", b'3', "", b""),
            entry("lib", b'2', "usr/lib", b""),
            entry("a", b'0', "", b"a"),
            entry("b", b'1', "a", b""),
            vec![0; 1024],
        ]
        .concat();
        let files = all(&unpack(&tarball).unwrap());
        let file = &files[&format!("/{long}")];
        assert_eq!(file.data, b"some data");
        assert_eq!((file.uid, file.gid, file.seconds), (1, 2, 1_700_000_000));
        assert_eq!(&file.attributes[16..30], b"capability\x01\n\x00=");
        assert_eq!(files["/dev/console"].device, 0x501);
        assert_eq!(files["/lib"].data, b"usr/lib");
        assert_eq!(files["/a"].number, files["/b"].number);
        assert_eq!(files["/a"].seconds, 0o1750);
    }

    #[test]
    fn l_fr2_a_tarball_that_ends_early_or_is_not_known_is_refused() {
        let whole = entry("a", b'0', "", &[1; 5000]);
        assert!(unpack(&whole).is_err());
        assert!(unpack(&whole[..2000]).is_err());
        assert!(unpack(&[entry("a", b'S', "", b""), vec![0; 1024]].concat()).is_err());
        let mut broken = [whole, vec![0; 1024]].concat();
        assert!(unpack(&broken).is_ok());
        broken[3] = b'x';
        assert!(unpack(&broken).is_err());
    }
}
