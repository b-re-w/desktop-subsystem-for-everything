//! Copies a distribution's files from one file system to another, with all that Linux knows of them.
//!
//! What DSL's first builds kept in one disk goes to the user's new places so
//! ([`crate::distribution`]). The copy has the same owners, modes, times, extended attributes
//! (POSIX ACLs, capabilities and what the layers of a distribution or a container say of a file
//! are among them), hard links, holes, devices and the marks of `chattr`. What was read leaves
//! the kernel's cache at once, or a large copy would fill the computer's memory with it.
//!
//! Every file is reached through the descriptor of its folder (`/proc/self/fd/<number>/<name>`), so
//! no path is ever too long.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{lchown, FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::sys::{c_path, fail};

/// How much is read at a time.
const CHUNK: usize = 1 << 20;
/// So much of it that is all zeros stays a hole.
const PIECE: usize = 64 << 10;

/// The marks of `chattr` that a user sets: `s`, `u`, `S`, `i`, `a`, `d`, `A`, `D` and `T`. The
/// others are the file system's own.
const MARKS: libc::c_int = 0x0003_00fb;
const FS_IOC_GETFLAGS: u64 = 0x8008_6601;
const FS_IOC_SETFLAGS: u64 = 0x4008_6602;

/// Copies the folder `from` and all that is in it to `to`, which is not there yet. `links` is a folder
/// beside it, on the same file system, that nothing else uses: it is gone at the end.
pub fn copy(from: &Path, to: &Path, links: &Path) -> io::Result<()> {
    more_descriptors()?;
    fs::create_dir(links)?;
    let mut copy = Copy {
        links: File::open(links)?,
        linked: BTreeMap::new(),
        chunk: vec![0; CHUNK],
    };
    copy.one(from, to)?;
    let linked = std::mem::take(&mut copy.linked);
    for (number, marks) in linked {
        let name = beside(&copy.links, OsStr::new(&number.to_string()));
        // Nobody may take a name from a file that is marked, so its marks come after that.
        let marked = match marks {
            0 => None,
            _ => Some(open_to_mark(&name)?),
        };
        fs::remove_file(&name)?;
        if let Some(file) = marked {
            mark(&file, marks)?;
        }
    }
    fs::remove_dir(links)
}

struct Copy {
    /// The folder with a name of each file that has several.
    links: File,
    /// Those files by their numbers, with their marks.
    linked: BTreeMap<u64, libc::c_int>,
    chunk: Vec<u8>,
}

impl Copy {
    /// Copies the file `from`, of whatever kind, to `to`.
    fn one(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        self.copied(from, to).map_err(|why| {
            // A folder's own error already says where: the path is through a descriptor.
            let name = from.file_name().unwrap_or_default().to_string_lossy();
            io::Error::new(why.kind(), format!("{name}: {why}"))
        })
    }

    fn copied(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let about = fs::symlink_metadata(from)?;
        if about.is_dir() {
            fs::create_dir(to)?;
            let (source, target) = (folder(from)?, folder(to)?);
            for entry in fs::read_dir(through(&source))? {
                let name = entry?.file_name();
                self.one(&beside(&source, &name), &beside(&target, &name))?;
            }
            // After what is in it, which changes its times and would take over its default ACL.
            describe(from, to, &about)?;
            return mark(&target, marks_of(&source)?);
        }
        let has_more_names = about.nlink() > 1;
        let shared = beside(&self.links, OsStr::new(&about.ino().to_string()));
        if has_more_names && self.linked.contains_key(&about.ino()) {
            return fs::hard_link(&shared, to);
        }
        let kind = about.file_type();
        let mut marks = 0;
        if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
        } else if kind.is_file() {
            let source = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NOATIME)
                .open(from)?;
            marks = marks_of(&source)?;
            let target = File::create_new(to)?;
            self.contents(&source, &target, about.len())?;
        } else if kind.is_socket()
            || kind.is_fifo()
            || kind.is_char_device()
            || kind.is_block_device()
        {
            // SAFETY: a NUL-terminated path.
            let made = unsafe {
                libc::mknod(
                    c_path(to).as_ptr(),
                    about.mode() as libc::mode_t,
                    about.rdev() as libc::dev_t,
                )
            };
            if made != 0 {
                return Err(fail("making it"));
            }
        }
        describe(from, to, &about)?;
        if has_more_names {
            fs::hard_link(to, &shared)?;
            self.linked.insert(about.ino(), marks);
            return Ok(());
        }
        match marks {
            0 => Ok(()),
            _ => mark(&open_to_mark(to)?, marks),
        }
    }

    /// Copies what a file of `length` bytes holds. Its holes stay holes.
    fn contents(&mut self, from: &File, to: &File, length: u64) -> io::Result<()> {
        let mut at = 0;
        while at < length {
            // Past the last bytes there is only a hole.
            let Some(begin) = seek(from, at, libc::SEEK_DATA)? else {
                break;
            };
            let end = seek(from, begin, libc::SEEK_HOLE)?.unwrap_or(length);
            at = begin;
            while at < end {
                let most = (end - at).min(CHUNK as u64) as usize;
                let got = from.read_at(&mut self.chunk[..most], at)?;
                if got == 0 {
                    let why = format!("it ends at {at} and not at {length}");
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, why));
                }
                // Not every file system says where its holes are. EROFS gives zeros for them.
                for (number, piece) in self.chunk[..got].chunks(PIECE).enumerate() {
                    if piece.iter().any(|byte| *byte != 0) {
                        to.write_all_at(piece, at + (number * PIECE) as u64)?;
                    }
                }
                forget(from, at, got);
                at += got as u64;
            }
        }
        // A hole at the end.
        match to.metadata()?.len() < length {
            true => to.set_len(length),
            false => Ok(()),
        }
    }
}

/// Has the kernel let go of what it read of a file.
pub fn forget(file: &File, at: u64, length: usize) {
    let (at, length) = (at as libc::off_t, length as libc::off_t);
    // SAFETY: plain values. It is advice: nothing depends on it.
    unsafe { libc::posix_fadvise(file.as_raw_fd(), at, length, libc::POSIX_FADV_DONTNEED) };
}

/// Where the next bytes or the next hole after `at` are, as `whence` says; `None` when there are none.
pub fn seek(file: &File, at: u64, whence: libc::c_int) -> io::Result<Option<u64>> {
    // SAFETY: plain values.
    let found = unsafe { libc::lseek(file.as_raw_fd(), at as libc::off_t, whence) };
    match u64::try_from(found) {
        Ok(found) => Ok(Some(found)),
        Err(_) => match io::Error::last_os_error() {
            why if why.raw_os_error() == Some(libc::ENXIO) => Ok(None),
            why => Err(why),
        },
    }
}

/// Gives `to` the owner, mode, extended attributes and times of `from`.
fn describe(from: &Path, to: &Path, about: &fs::Metadata) -> io::Result<()> {
    // Another owner takes the set-user-id mode and the capabilities away, so it is first.
    lchown(to, Some(about.uid()), Some(about.gid()))?;
    if !about.is_symlink() {
        fs::set_permissions(to, about.permissions())?;
    }
    let (from, to) = (c_path(from), c_path(to));
    for name in attributes(&from)? {
        let value = attribute(&from, &name)?;
        // SAFETY: NUL-terminated strings, and a value of this length.
        let set = unsafe {
            let value = (value.as_ptr().cast(), value.len());
            libc::lsetxattr(to.as_ptr(), name.as_ptr(), value.0, value.1, 0)
        };
        if set != 0 {
            return Err(fail(&format!("its attribute {}", name.to_string_lossy())));
        }
    }
    let time = |seconds: i64, nanoseconds: i64| libc::timespec {
        tv_sec: seconds as libc::time_t,
        tv_nsec: nanoseconds as libc::c_long,
    };
    let times = [
        time(about.atime(), about.atime_nsec()),
        time(about.mtime(), about.mtime_nsec()),
    ];
    let flags = libc::AT_SYMLINK_NOFOLLOW;
    // SAFETY: a NUL-terminated path and two times.
    match unsafe { libc::utimensat(libc::AT_FDCWD, to.as_ptr(), times.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(fail("its times")),
    }
}

/// The names of a file's extended attributes.
pub fn attributes(path: &CStr) -> io::Result<Vec<CString>> {
    let names = grown(|room, size| {
        // SAFETY: a NUL-terminated path, and room of this size.
        unsafe { libc::llistxattr(path.as_ptr(), room.cast(), size) }
    });
    match names {
        Ok(names) => Ok(names
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .map(|name| CString::new(name).expect("split at each NUL"))
            .collect()),
        Err(why) if why.raw_os_error() == Some(libc::EOPNOTSUPP) => Ok(Vec::new()),
        Err(why) => Err(why),
    }
}

pub fn attribute(path: &CStr, name: &CStr) -> io::Result<Vec<u8>> {
    // SAFETY: NUL-terminated strings, and room of this size.
    grown(|room, size| unsafe { libc::lgetxattr(path.as_ptr(), name.as_ptr(), room.cast(), size) })
}

/// What a call gives that says how much room it needs when it is given none.
fn grown(call: impl Fn(*mut u8, usize) -> isize) -> io::Result<Vec<u8>> {
    let said = |length: isize| usize::try_from(length).map_err(|_| io::Error::last_os_error());
    let mut bytes = vec![0; said(call(std::ptr::null_mut(), 0))?];
    if !bytes.is_empty() {
        let length = said(call(bytes.as_mut_ptr(), bytes.len()))?;
        bytes.truncate(length);
    }
    Ok(bytes)
}

fn marks_of(file: &File) -> io::Result<libc::c_int> {
    let mut marks: libc::c_int = 0;
    // SAFETY: the call writes one number of this size.
    match unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_GETFLAGS as _, &raw mut marks) } {
        0 => Ok(marks & MARKS),
        _ => match io::Error::last_os_error() {
            // A file system without them.
            why if [Some(libc::ENOTTY), Some(libc::EOPNOTSUPP)].contains(&why.raw_os_error()) => {
                Ok(0)
            }
            why => Err(why),
        },
    }
}

/// Gives a file `marks` beside those that its file system set.
fn mark(file: &File, marks: libc::c_int) -> io::Result<()> {
    if marks == 0 {
        return Ok(());
    }
    let mut all: libc::c_int = 0;
    // SAFETY: each call takes one number of this size.
    let done = unsafe {
        let fd: RawFd = file.as_raw_fd();
        libc::ioctl(fd, FS_IOC_GETFLAGS as _, &raw mut all) == 0 && {
            all |= marks;
            libc::ioctl(fd, FS_IOC_SETFLAGS as _, &raw const all) == 0
        }
    };
    match done {
        true => Ok(()),
        false => Err(fail("its marks")),
    }
}

fn open_to_mark(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

pub fn folder(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

/// The path of an open folder.
fn through(folder: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd()))
}

/// The path of the file `name` in an open folder.
pub fn beside(folder: &File, name: &OsStr) -> PathBuf {
    through(folder).join(name)
}

/// Lets this process have as many descriptors as it may: the copy has two for each folder that it is in.
pub fn more_descriptors() -> io::Result<()> {
    // SAFETY: a structure of the call's own.
    unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            return Err(fail("the limit of descriptors"));
        }
        limit.rlim_cur = limit.rlim_max;
        match libc::setrlimit(libc::RLIMIT_NOFILE, &limit) {
            0 => Ok(()),
            _ => Err(fail("the limit of descriptors")),
        }
    }
}
