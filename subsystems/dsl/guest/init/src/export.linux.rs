//! Writes one distribution to a tarball for the host (`dsl export`), in a process of its own as the one
//! that mounts a distribution's disks: others start, run and end meanwhile.
//!
//! The tarball has the distribution's files as its own programs see them, the user's over its
//! publisher's, and nothing of DSL's. It goes over a link of the host's in frames, of which the last one
//! says that it is whole.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use dsl_base_protocol::files::{
    EXPORTED, EXPORT_BYTES, EXPORT_DONE, EXPORT_FAILED, EXPORT_LINK, TURNED_ON,
};
use dsx_files::image::tar_writer::{end, header, Entry, Kind};
use dsx_transport::{host_link, Connection};

use crate::carry::{attribute, attributes, beside, folder, forget, more_descriptors, seek};
use crate::distribution::Distribution;
use crate::services;
use crate::sys::c_path;

/// How many bytes go in one frame, beside the first one.
const CHUNK: usize = 1 << 20;

/// More parts than this between holes are not told apart: whoever reads the tarball keeps them in
/// memory.
const MOST_PARTS: usize = 1 << 20;

/// The word with which this program is run once more to write a distribution's tarball.
pub const EXPORT: &str = "export";

/// The whole of that process. The host hears over the link what went wrong.
pub fn main(id: &str) -> ! {
    let done = run(id);
    if let Err(why) = &done {
        eprintln!("dsl-init: {id} is not exported: {why}");
    }
    std::process::exit(i32::from(done.is_err()));
}

/// Sends the tarball of the distribution `id`.
fn run(id: &str) -> io::Result<()> {
    let link = host_link::link(EXPORT_LINK)?
        .ok_or_else(|| io::Error::other("the host does not take the tarball"))?;
    let mut host = host_link::framed(link);
    host.send(id.as_bytes())
        .map_err(|why| io::Error::other(why.to_string()))?;
    let done = write(id, &mut *host);
    let last = match &done {
        Ok(()) => vec![EXPORT_DONE],
        Err(why) => [&[EXPORT_FAILED][..], why.to_string().as_bytes()].concat(),
    };
    host.send(&last)
        .map_err(|why| io::Error::other(why.to_string()))?;
    // The host closes the connection once it has all of it. This ends after that, so that the
    // host hears of the end when nothing is on its way any more.
    let _ = host.recv(None);
    done
}

fn write(id: &str, host: &mut dyn Connection) -> io::Result<()> {
    more_descriptors()?;
    let layers = Distribution::layers_alone(id)?;
    let mut tarball = Tarball {
        host,
        frame: vec![EXPORT_BYTES],
        names: BTreeMap::new(),
        user: layers.user,
    };
    tarball.folder(&folder(&layers.root)?, &mut Vec::new())?;
    tarball.add(&end(&[EXPORTED]))?;
    tarball.send()
}

struct Tarball<'a> {
    host: &'a mut dyn Connection,
    /// The next frame, as far as it is filled.
    frame: Vec<u8>,
    /// The first name of each file that has several, by the file's device and number.
    names: BTreeMap<(u64, u64), Vec<u8>>,
    /// Where the user's own files are, below the publisher's.
    user: PathBuf,
}

impl Tarball<'_> {
    fn add(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let (now, later) = bytes.split_at(bytes.len().min(CHUNK + 1 - self.frame.len()));
            self.frame.extend_from_slice(now);
            bytes = later;
            if self.frame.len() > CHUNK {
                self.send()?;
            }
        }
        Ok(())
    }

    fn send(&mut self) -> io::Result<()> {
        let sent = self.host.send(&self.frame);
        self.frame.truncate(1);
        sent.map_err(|why| io::Error::other(format!("the host takes no more: {why}")))
    }

    /// Adds all that is in an open folder. `path` is the folder's in the tarball, and is so again at the
    /// end. A folder comes before what is in it.
    fn folder(&mut self, open: &File, path: &mut Vec<u8>) -> io::Result<()> {
        let mut names = Vec::new();
        for entry in fs::read_dir(beside(open, OsStr::new(".")))? {
            names.push(entry?.file_name());
        }
        names.sort();
        let length = path.len();
        for name in names {
            if length > 0 {
                path.push(b'/');
            }
            path.extend_from_slice(name.as_bytes());
            self.one(&beside(open, &name), path).map_err(|why| {
                let shown = String::from_utf8_lossy(path).into_owned();
                io::Error::new(why.kind(), format!("/{shown}: {why}"))
            })?;
            path.truncate(length);
        }
        Ok(())
    }

    fn one(&mut self, place: &Path, path: &mut Vec<u8>) -> io::Result<()> {
        let about = fs::symlink_metadata(place)?;
        let file = about.file_type();
        if file.is_socket() {
            // It is of the program that made it, which makes it again. No tarball has any.
            return Ok(());
        }
        let device = about.rdev() as libc::dev_t;
        let device = (libc::major(device) as u32, libc::minor(device) as u32);
        let number = (about.dev(), about.ino());
        let has_more_names = !file.is_dir() && about.nlink() > 1;
        let first = self.names.get(&number).cloned();
        let target;
        let mut open = None;
        let mut parts = Vec::new();
        let kind = if let Some(first) = first.as_deref().filter(|_| has_more_names) {
            Kind::Same(first)
        } else if file.is_dir() {
            Kind::Folder
        } else if file.is_symlink() {
            target = fs::read_link(place)?;
            Kind::Link(target.as_os_str().as_bytes())
        } else if file.is_char_device() {
            Kind::Character(device.0, device.1)
        } else if file.is_block_device() {
            Kind::Block(device.0, device.1)
        } else if file.is_fifo() {
            Kind::Pipe
        } else {
            let source = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(place)?;
            parts = parts_of(&source, about.len())?;
            open = Some(source);
            Kind::File {
                size: about.len(),
                parts: &parts,
            }
        };
        let mut attributes = Vec::new();
        if first.is_none() {
            let place = c_path(place);
            for name in self::attributes(&place)? {
                let value = attribute(&place, &name)?;
                attributes.push((name.into_bytes(), value));
            }
        }
        let path_there = Path::new(OsStr::from_bytes(path));
        let marks: &[&str] = match services::is_turned_on(&self.user, path_there) {
            true => &[TURNED_ON],
            false => &[],
        };
        let (bytes, rest) = header(&Entry {
            path,
            mode: about.mode() & 0o7777,
            uid: about.uid(),
            gid: about.gid(),
            seconds: about.mtime(),
            nanoseconds: about.mtime_nsec() as u32,
            attributes: &attributes,
            marks,
            kind,
        });
        self.add(&bytes)?;
        if let Some(open) = open {
            let mut chunk = vec![0; CHUNK];
            for (begin, length) in parts {
                self.part(&open, begin, length, &mut chunk)?;
            }
            self.add(&[0; 512][..rest])?;
        }
        if has_more_names && first.is_none() {
            self.names.insert(number, path.clone());
        }
        match file.is_dir() {
            true => self.folder(&folder(place)?, path),
            false => Ok(()),
        }
    }

    fn part(&mut self, open: &File, begin: u64, length: u64, chunk: &mut [u8]) -> io::Result<()> {
        let mut done = 0;
        while done < length {
            let most = (length - done).min(CHUNK as u64) as usize;
            let read = open.read_at(&mut chunk[..most], begin + done)?;
            if read == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.add(&chunk[..read])?;
            // Or all of the distribution would be in the memory at the end.
            forget(open, begin + done, read);
            done += read as u64;
        }
        Ok(())
    }
}

/// Where a file of `length` bytes has something else than holes.
fn parts_of(file: &File, length: u64) -> io::Result<Vec<(u64, u64)>> {
    let mut parts = Vec::new();
    let mut at = 0;
    while at < length {
        let Some(begin) = seek(file, at, libc::SEEK_DATA)? else {
            break;
        };
        let end = seek(file, begin, libc::SEEK_HOLE)?
            .unwrap_or(length)
            .min(length);
        if begin >= length || end <= begin {
            break;
        }
        if parts.len() == MOST_PARTS {
            return Ok(vec![(0, length)]);
        }
        parts.push((begin, end - begin));
        at = end;
    }
    Ok(parts)
}
