//! Opens files of the folders the user opened to an app, and hands them over.
//!
//! The kernel refuses the app everything there. Each file it asks for is opened here as the user,
//! below the folder and through no link that leads out of it, with no more rights than the folder
//! was opened with; the open file is then given to the program that asked. The user's files and
//! folders get no rule for the app, so nothing on them has to be undone.

use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::FromRawHandle;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use dsw_view::paths::below;
use dsw_view::wire::{access, allowed, Answer, Ask, COPIES, EXTENDED, LONGEST, OPEN};
use dsx_base::user::OwnedHandle;
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    NtCreateFile, NtSetInformationFile, FILE_DIRECTORY_FILE, FILE_OPEN_IF, FILE_OVERWRITE_IF,
    FILE_SYNCHRONOUS_IO_NONALERT,
};
use windows_sys::Win32::Foundation::{
    DuplicateHandle, DUPLICATE_CLOSE_SOURCE, DUPLICATE_SAME_ACCESS, ERROR_PIPE_BUSY,
    ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, STATUS_ACCESS_DENIED, STATUS_NAME_TOO_LONG,
    STATUS_SHARING_VIOLATION, STATUS_USER_MAPPED_FILE, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFinalPathNameByHandleW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_LIST_DIRECTORY, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, SYNCHRONIZE,
};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    WaitNamedPipeW, NMPWAIT_WAIT_FOREVER, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_DUP_HANDLE,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use crate::keys::Rules;
use crate::{failed, wide};

const ANY_CASE: u32 = 0x40;
/// No name on the way may be a link (`OBJ_DONT_REPARSE`).
const NO_LINKS: u32 = 0x1000;
const SHARED: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// An open folder, by which what is below it is named.
pub struct Folder(OwnedHandle);

// SAFETY: a handle of the kernel, which any thread may use.
unsafe impl Send for Folder {}
// SAFETY: as above.
unsafe impl Sync for Folder {}

impl Folder {
    /// Opens the folder `path` of the host. The path itself is the user's own words, so links in it
    /// are followed.
    pub fn open(path: &str) -> Result<Folder, String> {
        let letters = wide(path);
        // SAFETY: the path ends with a zero.
        let folder = unsafe {
            CreateFileW(
                letters.as_ptr(),
                FILE_LIST_DIRECTORY | FILE_TRAVERSE | SYNCHRONIZE,
                SHARED,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                null_mut(),
            )
        };
        if folder == INVALID_HANDLE_VALUE {
            return Err(failed(&format!("opening {path}")));
        }
        Ok(Folder(OwnedHandle(folder)))
    }

    /// Calls the kernel with the name `rest` below this folder.
    fn named(&self, rest: &str, call: impl FnOnce(&OBJECT_ATTRIBUTES) -> i32) -> i32 {
        let mut letters: Vec<u16> = rest.encode_utf16().collect();
        let Ok(length) = u16::try_from(letters.len() * 2) else {
            return STATUS_NAME_TOO_LONG;
        };
        let name = UNICODE_STRING {
            Length: length,
            MaximumLength: length,
            Buffer: letters.as_mut_ptr(),
        };
        call(&OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: self.0 .0,
            ObjectName: &name,
            Attributes: ANY_CASE | NO_LINKS,
            SecurityDescriptor: null(),
            SecurityQualityOfService: null(),
        })
    }

    /// Opens or makes the file `rest` below this folder: the kernel's answer, what was done, and
    /// the open file.
    fn file(&self, rest: &str, how: &How) -> (i32, u32, Option<OwnedHandle>) {
        let mut file = null_mut();
        let mut outcome = IO_STATUS_BLOCK::default();
        let extended = Extended {
            flags: how.extended,
            attributes: null(),
            length: 0,
        };
        let (more, length, options) = if how.extended == 0 {
            (null(), 0, how.options)
        } else {
            let length = size_of::<Extended>() as u32;
            ((&raw const extended).cast(), length, how.options | EXTENDED)
        };
        let status = self.named(rest, |object| {
            // SAFETY: all pointers outlive the call.
            unsafe {
                NtCreateFile(
                    &mut file,
                    how.access,
                    object,
                    &mut outcome,
                    null(),
                    how.attributes,
                    how.share,
                    how.disposition,
                    options,
                    more,
                    length,
                )
            }
        });
        let file = (status >= 0).then(|| OwnedHandle(file));
        (status, outcome.Information as u32, file)
    }

    /// Opens the folder `rest` below this one, for as long as nobody else removes or moves it or
    /// one above it. Fails when somebody else has it so.
    pub fn held(&self, rest: &str) -> Result<Folder, String> {
        let how = How {
            access: FILE_LIST_DIRECTORY | FILE_TRAVERSE | access::DELETE | SYNCHRONIZE,
            share: FILE_SHARE_READ | FILE_SHARE_WRITE,
            options: FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
            ..How::LOOK
        };
        let (status, _, folder) = self.file(rest, &how);
        folder
            .map(Folder)
            .ok_or_else(|| format!("holding the app's folder {rest}: status {status:#x}"))
    }

    /// Opens the file `rest` below this folder to look at it.
    pub fn look(&self, rest: &str) -> Option<File> {
        self.file(rest, &How::LOOK).2.map(as_file)
    }

    /// Makes the file `rest` below this folder or empties it, and keeps everybody else out of it
    /// while it is open. `None` when a program that runs has it.
    pub fn new_file(&self, rest: &str) -> Result<Option<File>, i32> {
        let how = How {
            access: FILE_GENERIC_WRITE,
            share: 0,
            disposition: FILE_OVERWRITE_IF,
            ..How::LOOK
        };
        match self.file(rest, &how) {
            (_, _, Some(file)) => Ok(Some(as_file(file))),
            (STATUS_SHARING_VIOLATION | STATUS_USER_MAPPED_FILE, ..) => Ok(None),
            (status, ..) => Err(status),
        }
    }

    /// Makes the folder `rest` below this one and those on the way that are not there.
    pub fn make_all(&self, rest: &str) -> Result<(), String> {
        rest.match_indices('\\')
            .map(|(at, _)| at)
            .chain([rest.len()])
            .try_for_each(|end| self.make(&rest[..end]))
    }

    /// Makes the folder `rest` below this one, when it is not there.
    pub fn make(&self, rest: &str) -> Result<(), String> {
        let how = How {
            access: FILE_LIST_DIRECTORY | SYNCHRONIZE,
            disposition: FILE_OPEN_IF,
            options: FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
            ..How::LOOK
        };
        match self.file(rest, &how) {
            (_, _, Some(_)) => Ok(()),
            (status, ..) => Err(format!(
                "making the app's folder {rest}: status {status:#x}"
            )),
        }
    }
}

/// `EXTENDED_CREATE_INFORMATION`: more about how a file is opened.
#[repr(C)]
struct Extended {
    flags: u64,
    /// The file's extended attributes, and how long they are.
    attributes: *const c_void,
    length: u32,
}

/// How a file is opened, in the kernel's own numbers.
struct How {
    access: u32,
    attributes: u32,
    share: u32,
    disposition: u32,
    options: u32,
    /// What [`Extended`] says; 0 for nothing.
    extended: u64,
}

impl How {
    /// To look at what is there.
    const LOOK: How = How {
        access: FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        attributes: FILE_ATTRIBUTE_NORMAL,
        share: SHARED,
        disposition: OPEN,
        options: FILE_SYNCHRONOUS_IO_NONALERT,
        extended: 0,
    };
}

/// A folder the user opened to the app.
pub struct Offered {
    path: String,
    writes: bool,
    folder: Folder,
}

impl Offered {
    pub fn open(folders: &[(String, bool)]) -> Result<Vec<Offered>, String> {
        folders
            .iter()
            .map(|(path, writes)| {
                Ok(Offered {
                    path: path.clone(),
                    writes: *writes,
                    folder: Folder::open(path)?,
                })
            })
            .collect()
    }
}

/// The folder of `folders` that `path` is in, and the rest of the path below it.
fn place<'a, 'b>(folders: &'a [Offered], path: &'b str) -> Option<(&'a Offered, &'b str)> {
    folders
        .iter()
        .filter_map(|offered| Some((offered, below(path, &offered.path)?)))
        // The innermost one the user opened says what may be done there.
        .min_by_key(|(_, rest)| rest.len())
        .filter(|(_, rest)| !rest.split('\\').any(|name| name == "." || name == ".."))
}

/// Opens the file `path` to read it, when it is in one of `folders`.
pub fn read(folders: &[Offered], path: &str) -> Option<File> {
    let (offered, rest) = place(folders, path)?;
    let how = How {
        access: FILE_GENERIC_READ,
        ..How::LOOK
    };
    offered.folder.file(rest, &how).2.map(as_file)
}

fn as_file(file: OwnedHandle) -> File {
    let file = std::mem::ManuallyDrop::new(file);
    // SAFETY: the handle is the file's alone from here on.
    unsafe { File::from_raw_handle(file.0) }
}

/// What answers the programs of one run.
struct Desk {
    folders: Vec<Offered>,
    /// The job the programs are in: nobody else is answered.
    job: HANDLE,
    leaving: AtomicBool,
}

// SAFETY: the job is a handle of the kernel, which any thread may use, and outlives the threads.
unsafe impl Send for Desk {}
// SAFETY: as above.
unsafe impl Sync for Desk {}

fn refused(status: i32) -> Answer {
    Answer {
        status,
        ..Answer::default()
    }
}

impl Desk {
    fn answer(&self, ask: Ask, asking: &OwnedHandle) -> Answer {
        match ask {
            Ask::Open {
                path,
                access,
                attributes,
                share,
                disposition,
                options,
                extended,
            } => {
                let Some((offered, rest)) = place(&self.folders, &path) else {
                    return refused(STATUS_ACCESS_DENIED);
                };
                let Some(mut access) = allowed(access, disposition, options, offered.writes) else {
                    return refused(STATUS_ACCESS_DENIED);
                };
                if rest.is_empty() {
                    // What is in the folder is open to the app, and the folder itself stays.
                    access &= !access::DELETE;
                }
                let how = How {
                    access,
                    attributes,
                    share,
                    disposition,
                    options: options & !EXTENDED,
                    // The rest is not for a program inside to say.
                    extended: extended & COPIES,
                };
                let (status, information, file) = offered.folder.file(rest, &how);
                match file {
                    Some(file) => hand_over(file, asking, status, information),
                    None => refused(status),
                }
            }
            Ask::Rename {
                file,
                path,
                flags,
                link,
            } => self
                .rename(file, &path, flags, link, asking)
                .unwrap_or(refused(STATUS_ACCESS_DENIED)),
        }
    }

    fn rename(
        &self,
        file: u64,
        path: &str,
        flags: u32,
        link: bool,
        asking: &OwnedHandle,
    ) -> Option<Answer> {
        let (offered, rest) = place(&self.folders, path)?;
        let file = copied(asking.0, file as usize as HANDLE, unsafe {
            // SAFETY: the call takes nothing.
            GetCurrentProcess()
        })?;
        let file = OwnedHandle(file);
        // The file must be one of the user's that the app may change too: with a file of its own
        // the app would leave its rules on what is in the user's folder.
        let from = final_path(&file)?;
        let is_changed = |offered: &Offered| {
            offered.writes
                && final_path(&offered.folder.0)
                    .and_then(|folder| Some(!below(&from, &folder)?.is_empty()))
                    .unwrap_or(false)
        };
        if !offered.writes || rest.is_empty() || !self.folders.iter().any(is_changed) {
            return None;
        }
        // The folder of the new name is opened first, through no link, and names the file.
        let (above, name) = rest.rsplit_once('\\').unwrap_or(("", rest));
        let how = How {
            access: FILE_TRAVERSE | SYNCHRONIZE,
            attributes: 0,
            options: FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
            ..How::LOOK
        };
        let (status, _, folder) = offered.folder.file(above, &how);
        let Some(folder) = folder else {
            return Some(refused(status));
        };
        let letters: Vec<u16> = name.encode_utf16().collect();
        // `FILE_RENAME_INFORMATION`: the flags, the folder, the length of the name, the name.
        let size = 20 + letters.len() * 2;
        let mut room = vec![0u64; size.div_ceil(8).max(3)];
        let start = room.as_mut_ptr().cast::<u8>();
        let class = if link {
            FILE_LINK_WITH_FLAGS
        } else {
            FILE_RENAME_WITH_FLAGS
        };
        let mut outcome = IO_STATUS_BLOCK::default();
        // SAFETY: the room holds the three numbers at their places and the whole name.
        let status = unsafe {
            start.cast::<u32>().write(flags & KNOWN_FLAGS);
            start.add(8).cast::<HANDLE>().write(folder.0);
            start
                .add(16)
                .cast::<u32>()
                .write((letters.len() * 2) as u32);
            std::ptr::copy_nonoverlapping(
                letters.as_ptr(),
                start.add(20).cast::<u16>(),
                letters.len(),
            );
            NtSetInformationFile(
                file.0,
                &mut outcome,
                start.cast(),
                (room.len() * 8) as u32,
                class,
            )
        };
        Some(refused(status))
    }
}

const FILE_RENAME_WITH_FLAGS: i32 = 65;
const FILE_LINK_WITH_FLAGS: i32 = 72;
/// To replace what has the name, and to do so while it is open.
const KNOWN_FLAGS: u32 = 0x3;

/// A copy for the process `to` of the handle `handle` of the process `from`.
fn copied(from: HANDLE, handle: HANDLE, to: HANDLE) -> Option<HANDLE> {
    let mut copy = null_mut();
    // SAFETY: both processes are open to copy handles, and the kernel checks the handle.
    let done = unsafe { DuplicateHandle(from, handle, to, &mut copy, 0, 0, DUPLICATE_SAME_ACCESS) };
    (done != 0).then_some(copy)
}

fn hand_over(file: OwnedHandle, asking: &OwnedHandle, status: i32, information: u32) -> Answer {
    // SAFETY: the call takes nothing.
    match copied(unsafe { GetCurrentProcess() }, file.0, asking.0) {
        Some(copy) => Answer {
            status,
            information,
            file: copy as usize as u64,
        },
        None => refused(STATUS_ACCESS_DENIED),
    }
}

fn final_path(file: &OwnedHandle) -> Option<String> {
    let mut room = vec![0u16; 32768];
    // SAFETY: the room is as long as said.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.0,
            room.as_mut_ptr(),
            room.len() as u32,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    (length != 0 && length < room.len()).then(|| String::from_utf16_lossy(&room[..length]))
}

/// How many programs are answered at once. Opening a file takes as long as its disk does, and one
/// on a slow disk must not hold up the others.
const AT_ONCE: usize = 4;

/// Answers the programs of one run while it is there.
pub struct Counter {
    pipe: String,
    desk: Arc<Desk>,
    threads: Vec<JoinHandle<()>>,
}

impl Counter {
    /// Opens `folders` to the programs in `job`, whose container is `container`.
    ///
    /// # Safety
    ///
    /// `job` stays open for as long as the counter.
    pub unsafe fn open(
        folders: &[(String, bool)],
        user: &str,
        container: &str,
        job: HANDLE,
    ) -> Result<Counter, String> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let pipe = format!(
            r"\\.\pipe\dsw.{}.{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let folders = Offered::open(folders)?;
        let mut counter = Counter {
            pipe,
            desk: Arc::new(Desk {
                folders,
                job,
                leaving: AtomicBool::new(false),
            }),
            threads: Vec::new(),
        };
        let rules = Rules::new(&format!(
            "D:P(A;;GA;;;{user})(A;;GRGW;;;{container})S:(ML;;NW;;;LW)"
        ))?;
        for at in 0..AT_ONCE {
            let end = End::make(&counter.pipe, &rules, at == 0)?;
            let desk = counter.desk.clone();
            let thread = std::thread::Builder::new()
                .name("dsw offered files".into())
                .spawn(move || end.serve(&desk))
                .map_err(|why| format!("starting a thread: {why}"))?;
            counter.threads.push(thread);
        }
        Ok(counter)
    }

    /// The name programs inside ask at.
    pub fn pipe(&self) -> &str {
        &self.pipe
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        self.desk.leaving.store(true, Ordering::Release);
        let pipe = wide(&self.pipe);
        // Each thread waits for a program to ask. One that is called now sees that it may go, and
        // its end of the pipe goes with it, until there is none to call.
        loop {
            // SAFETY: the name ends with a zero.
            let called = unsafe {
                CreateFileW(
                    pipe.as_ptr(),
                    FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    0,
                    null_mut(),
                )
            };
            if called != INVALID_HANDLE_VALUE {
                drop(OwnedHandle(called));
                continue;
            }
            let why = std::io::Error::last_os_error().raw_os_error();
            if why != Some(ERROR_PIPE_BUSY as i32) {
                break;
            }
            // SAFETY: the name ends with a zero.
            unsafe { WaitNamedPipeW(pipe.as_ptr(), NMPWAIT_WAIT_FOREVER) };
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// One end of the pipe.
struct End(OwnedHandle);

// SAFETY: a handle of the kernel, which any thread may use.
unsafe impl Send for End {}

impl End {
    fn make(pipe: &str, rules: &Rules, is_first: bool) -> Result<End, String> {
        let name = wide(pipe);
        // Nobody else may have made a pipe of this name before.
        let first = if is_first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        // SAFETY: the name ends with a zero, and the rules outlive the call.
        let end = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | first,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                AT_ONCE as u32,
                16,
                LONGEST as u32,
                0,
                &rules.attributes(),
            )
        };
        if end == INVALID_HANDLE_VALUE {
            return Err(failed("making the pipe offered files are asked at"));
        }
        Ok(End(OwnedHandle(end)))
    }

    fn serve(&self, desk: &Desk) {
        let pipe = self.0 .0;
        let mut room = vec![0u8; LONGEST];
        loop {
            // SAFETY: the pipe is open, and every buffer is as long as said.
            unsafe {
                if ConnectNamedPipe(pipe, null_mut()) == 0 {
                    let why = std::io::Error::last_os_error().raw_os_error();
                    if why != Some(ERROR_PIPE_CONNECTED as i32) {
                        // One that left before it was answered: the next one may ask.
                        if DisconnectNamedPipe(pipe) == 0 {
                            return;
                        }
                        continue;
                    }
                }
                if desk.leaving.load(Ordering::Acquire) {
                    return;
                }
                let mut length = 0;
                let read = ReadFile(
                    pipe,
                    room.as_mut_ptr(),
                    room.len() as u32,
                    &mut length,
                    null_mut(),
                );
                if read != 0 {
                    if let (Some(ask), Some(asking)) =
                        (Ask::read(&room[..length as usize]), asking(pipe, desk.job))
                    {
                        let answer = desk.answer(ask, &asking);
                        let bytes = answer.bytes();
                        let mut written = 0;
                        let told = WriteFile(
                            pipe,
                            bytes.as_ptr(),
                            bytes.len() as u32,
                            &mut written,
                            null_mut(),
                        );
                        if told == 0 && answer.file != 0 {
                            take_back(&asking, answer.file);
                        }
                        // The one who asked reads the answer and closes; disconnecting before
                        // would take the answer away.
                        ReadFile(
                            pipe,
                            room.as_mut_ptr(),
                            room.len() as u32,
                            &mut length,
                            null_mut(),
                        );
                    }
                }
                DisconnectNamedPipe(pipe);
            }
        }
    }
}

/// Closes a file that was handed over and that nobody learned of.
fn take_back(asking: &OwnedHandle, file: u64) {
    // SAFETY: the process is open to copy handles; with no target the handle is only closed.
    unsafe {
        DuplicateHandle(
            asking.0,
            file as usize as HANDLE,
            null_mut(),
            null_mut(),
            0,
            0,
            DUPLICATE_CLOSE_SOURCE,
        )
    };
}

/// The process that asks at `pipe`, when it is one of `job`.
unsafe fn asking(pipe: HANDLE, job: HANDLE) -> Option<OwnedHandle> {
    // SAFETY: the pipe is connected and the job open.
    unsafe {
        let mut id = 0;
        if GetNamedPipeClientProcessId(pipe, &mut id) == 0 || id == GetCurrentProcessId() {
            return None;
        }
        let process = OpenProcess(
            PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            id,
        );
        if process.is_null() {
            return None;
        }
        let process = OwnedHandle(process);
        let mut is_inside = 0;
        (IsProcessInJob(process.0, job, &mut is_inside) != 0 && is_inside != 0).then_some(process)
    }
}
