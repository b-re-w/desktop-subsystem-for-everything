//! The host's drives for a kernel whose process runs in a container.
//!
//! The container keeps its programs from every folder it is not let into, and a whole drive
//! cannot be let in: the host would have to write a new rule on each file of it. So a process
//! with the user's rights, beside the container, opens the files of the drives ([`serve`]) and
//! gives the kernel's process the open file. What is read and written goes from there straight
//! to the host, as with a folder that was let in: only what needs the user's rights is asked
//! for, which is to open, make, remove and rename.
//!
//! A request is its length (4 bytes), what is asked (1 byte), how (1 byte), two open files of
//! the asking process (8 bytes each, 0 for none) and two texts (the length in 2 bytes, then
//! UTF-8). An answer is one of the host's error codes (4 bytes, 0 when it was done) and two
//! numbers (8 bytes each). All numbers are little-endian.

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use windows_sys::Win32::Foundation::{
    DuplicateHandle, DUPLICATE_SAME_ACCESS, ERROR_ACCESS_DENIED, ERROR_INVALID_DATA, HANDLE,
};
use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_DISK};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};

use super::super::{Calls, Own};
use super::{drive, drives, For};
use crate::file_share::ninep::check_name;

const OPEN: u8 = 1;
const MAKE: u8 = 2;
const REMOVE: u8 = 3;
const RENAME: u8 = 4;
const SPELLED: u8 = 5;
const SPACE: u8 = 6;
const DRIVES: u8 = 7;

/// The longest request: two paths of the longest the host takes.
const LONGEST: usize = 256 << 10;

/// Opens a connection to the process that has the user's rights.
type Connect = Box<dyn Fn() -> Result<File> + Send + Sync>;

static BESIDE: OnceLock<Arc<Asking>> = OnceLock::new();

/// Has the drives' files opened by the process that `connect` connects to, instead of this one.
/// Once, before the first [`super::super::Folders`].
pub fn ask_through(connect: impl Fn() -> Result<File> + Send + Sync + 'static) {
    let _ = BESIDE.set(Arc::new(Asking {
        connect: Box::new(connect),
        idle: Mutex::new(Vec::new()),
    }));
}

/// How this process calls the host for the drives.
pub(in super::super) fn calls() -> Arc<dyn Calls> {
    match BESIDE.get() {
        Some(asking) => Arc::clone(asking) as Arc<dyn Calls>,
        None => Arc::new(Own),
    }
}

struct Asking {
    connect: Connect,
    /// The connections nobody asks over now: as many as were ever asked over at once.
    idle: Mutex<Vec<File>>,
}

struct Request<'a> {
    what: u8,
    how: u8,
    files: [Option<&'a File>; 2],
    texts: [&'a str; 2],
}

impl Asking {
    fn ask(&self, request: &Request) -> Result<(u64, u64)> {
        let mut bytes = vec![0; 4];
        bytes.extend([request.what, request.how]);
        for file in request.files {
            let number = file.map_or(0, |file| file.as_raw_handle() as u64);
            bytes.extend(number.to_le_bytes());
        }
        for text in request.texts {
            let length = u16::try_from(text.len()).map_err(|_| ErrorKind::InvalidInput)?;
            bytes.extend(length.to_le_bytes());
            bytes.extend(text.as_bytes());
        }
        let length = bytes.len() as u32 - 4;
        bytes[..4].copy_from_slice(&length.to_le_bytes());

        let idle = self.idle().pop();
        let mut pipe = match idle {
            Some(pipe) => pipe,
            None => (self.connect)()?,
        };
        let mut answer = [0; 20];
        pipe.write_all(&bytes)?;
        pipe.read_exact(&mut answer)?;
        self.idle().push(pipe);
        let (code, numbers) = answer.split_at(4);
        match i32::from_le_bytes(code.try_into().unwrap_or_default()) {
            0 => Ok((number(&numbers[..8]), number(&numbers[8..]))),
            code => Err(Error::from_raw_os_error(code)),
        }
    }

    fn idle(&self) -> std::sync::MutexGuard<'_, Vec<File>> {
        self.idle.lock().unwrap_or_else(|held| held.into_inner())
    }

    fn file(&self, request: &Request) -> Result<File> {
        let (file, _) = self.ask(request)?;
        // SAFETY: the other process put it into this one for this answer, and nothing else
        // owns it.
        Ok(unsafe { File::from_raw_handle(file as HANDLE) })
    }
}

fn number(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().unwrap_or_default())
}

fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or(ErrorKind::InvalidInput.into())
}

impl Calls for Asking {
    fn open(&self, path: &Path, purpose: For) -> Result<File> {
        self.file(&Request {
            what: OPEN,
            how: purpose as u8,
            files: [None, None],
            texts: [text(path)?, ""],
        })
    }

    fn make(&self, parent: &File, name: &str, folder: bool) -> Result<File> {
        self.file(&Request {
            what: MAKE,
            how: folder.into(),
            files: [Some(parent), None],
            texts: [name, ""],
        })
    }

    fn remove(&self, parent: &File, name: &str, folder: bool) -> Result<()> {
        self.ask(&Request {
            what: REMOVE,
            how: folder.into(),
            files: [Some(parent), None],
            texts: [name, ""],
        })
        .map(drop)
    }

    fn rename(
        &self,
        old: &File,
        old_name: &str,
        new: &File,
        new_name: &str,
        replace: bool,
    ) -> Result<()> {
        self.ask(&Request {
            what: RENAME,
            how: replace.into(),
            files: [Some(old), Some(new)],
            texts: [old_name, new_name],
        })
        .map(drop)
    }

    fn is_spelled(&self, path: &Path) -> Result<bool> {
        let request = Request {
            what: SPELLED,
            how: 0,
            files: [None, None],
            texts: [text(path)?, ""],
        };
        Ok(self.ask(&request)?.0 != 0)
    }

    fn space(&self, path: &Path) -> Result<(u64, u64)> {
        self.ask(&Request {
            what: SPACE,
            how: 0,
            files: [None, None],
            texts: [text(path)?, ""],
        })
    }

    fn drives(&self) -> Vec<(String, PathBuf)> {
        let request = Request {
            what: DRIVES,
            how: 0,
            files: [None, None],
            texts: ["", ""],
        };
        // What the host has none of is not listed, and neither is what cannot be asked for.
        let (letters, _) = self.ask(&request).unwrap_or_default();
        ('a'..='z')
            .enumerate()
            .filter(|(bit, _)| letters >> bit & 1 != 0)
            .filter_map(|(_, letter)| {
                let name = letter.to_string();
                Some((name.clone(), drive(&name)?))
            })
            .collect()
    }
}

/// Answers the process `client` over `pipe`, with the rights of whoever calls this, until the
/// pipe is closed.
///
/// The other end is not trusted: it may ask only for files of the host's drives, by names that
/// lead nowhere else, and gives no file but its own.
pub fn serve(pipe: &mut (impl Read + Write), client: u32) -> Result<()> {
    // SAFETY: plain call; what it gives is owned here.
    let client = unsafe {
        let client = OpenProcess(PROCESS_DUP_HANDLE, 0, client);
        if client.is_null() {
            return Err(Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(client)
    };
    let mut length = [0; 4];
    loop {
        match pipe.read_exact(&mut length) {
            Err(why) if why.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            read => read?,
        }
        let length = u32::from_le_bytes(length) as usize;
        if length > LONGEST {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut request = vec![0; length];
        pipe.read_exact(&mut request)?;
        let (code, first, second) = match answer(&request, &client) {
            Ok((first, second)) => (0, first, second),
            Err(why) => {
                let code = why.raw_os_error().unwrap_or(ERROR_INVALID_DATA as i32);
                (code, 0, 0)
            }
        };
        let mut bytes = [0; 20];
        bytes[..4].copy_from_slice(&code.to_le_bytes());
        bytes[4..12].copy_from_slice(&first.to_le_bytes());
        bytes[12..].copy_from_slice(&second.to_le_bytes());
        pipe.write_all(&bytes)?;
    }
}

fn answer(request: &[u8], client: &OwnedHandle) -> Result<(u64, u64)> {
    let wrong = || Error::from_raw_os_error(ERROR_INVALID_DATA as i32);
    let mut rest = request;
    let mut take = |count: usize| {
        let (taken, after) = rest.split_at_checked(count).ok_or_else(wrong)?;
        rest = after;
        Ok::<_, Error>(taken)
    };
    let (what, how) = match take(2)? {
        [what, how] => (*what, *how),
        _ => return Err(wrong()),
    };
    let files = [number(take(8)?), number(take(8)?)];
    let mut texts = [""; 2];
    for text in &mut texts {
        let length = take(2)?;
        let length = usize::from(u16::from_le_bytes([length[0], length[1]]));
        *text = std::str::from_utf8(take(length)?).map_err(|_| wrong())?;
    }
    let path = || on_drive(texts[0]);
    let name = |text| check_name(text).map(|()| text).map_err(|_| wrong());
    let own = Own;
    match what {
        OPEN => {
            let purpose = [
                For::Looking,
                For::Reading,
                For::Writing,
                For::Both,
                For::Direct,
                For::Changing,
            ];
            let purpose = purpose.into_iter().find(|purpose| *purpose as u8 == how);
            let file = own.open(&path()?, purpose.ok_or_else(wrong)?)?;
            Ok((give(&file, client)?, 0))
        }
        MAKE => {
            let file = own.make(&taken(files[0], client)?, name(texts[0])?, how != 0)?;
            Ok((give(&file, client)?, 0))
        }
        REMOVE => {
            own.remove(&taken(files[0], client)?, name(texts[0])?, how != 0)?;
            Ok((0, 0))
        }
        RENAME => {
            let (old, new) = (taken(files[0], client)?, taken(files[1], client)?);
            own.rename(&old, name(texts[0])?, &new, name(texts[1])?, how != 0)?;
            Ok((0, 0))
        }
        SPELLED => Ok((own.is_spelled(&path()?)?.into(), 0)),
        SPACE => own.space(&path()?),
        DRIVES => {
            let letters = drives()
                .iter()
                .filter_map(|(name, _)| Some(1 << (name.bytes().next()? - b'a')))
                .fold(0, |all, one: u64| all | one);
            Ok((letters, 0))
        }
        _ => Err(wrong()),
    }
}

/// The path `text` names, which is a drive or what is below one by plain names.
fn on_drive(text: &str) -> Result<PathBuf> {
    let bytes = text.as_bytes();
    let whole = bytes.first().is_some_and(u8::is_ascii_uppercase) && bytes[1..].starts_with(b":\\");
    let plain =
        whole && (bytes.len() == 3 || text[3..].split('\\').all(|name| check_name(name).is_ok()));
    if plain {
        Ok(text.into())
    } else {
        Err(Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32))
    }
}

/// The open file `number` of the process `client`, for this one too.
fn taken(number: u64, client: &OwnedHandle) -> Result<File> {
    let file = duplicate(number as HANDLE, raw(client), own())?;
    // SAFETY: made just now for this process, and owned here.
    let file = unsafe { File::from_raw_handle(file) };
    // SAFETY: an open handle. A pipe or a device has names below it too, and is no folder.
    if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
        return Err(Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32));
    }
    Ok(file)
}

/// Opens `file` in the process `client` too, and says by which number.
fn give(file: &File, client: &OwnedHandle) -> Result<u64> {
    duplicate(file.as_raw_handle(), own(), raw(client)).map(|file| file as u64)
}

fn duplicate(file: HANDLE, from: HANDLE, to: HANDLE) -> Result<HANDLE> {
    let mut made = std::ptr::null_mut();
    // SAFETY: two open processes, and room for the handle.
    let done = unsafe { DuplicateHandle(from, file, to, &mut made, 0, 0, DUPLICATE_SAME_ACCESS) };
    if done == 0 {
        return Err(Error::last_os_error());
    }
    Ok(made)
}

fn own() -> HANDLE {
    // SAFETY: plain call, which only gives a constant.
    unsafe { GetCurrentProcess() }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xfr21_only_plain_names_below_a_drive_are_opened_for_the_container() {
        for good in ["C:\\", "D:\\a b\\c.txt"] {
            assert_eq!(on_drive(good).unwrap(), Path::new(good));
        }
        let bad = [
            "",
            "C:",
            "c:\\x",
            "C:x",
            "C:\\a\\..\\b",
            "C:\\a\\",
            "C:\\NUL",
            "C:\\a:stream",
            "\\\\.\\pipe\\x",
            "\\\\?\\C:\\",
            "C:\\a/b",
            "é:\\",
        ];
        for bad in bad {
            assert!(on_drive(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn xfr21_a_request_that_ends_early_is_refused() {
        // SAFETY: plain call; the handle is this value's own.
        let me = unsafe {
            OwnedHandle::from_raw_handle(OpenProcess(PROCESS_DUP_HANDLE, 0, std::process::id()))
        };
        assert!(answer(&[], &me).is_err());
        assert!(answer(&[OPEN, 0, 0], &me).is_err());
        let mut none = vec![99, 0];
        none.resize(22, 0);
        assert!(answer(&none, &me).is_err());
    }
}
