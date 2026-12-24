//! Named pipes, on which a thread may read while another writes.

use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA,
    ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
    FILE_GENERIC_WRITE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PeekNamedPipe,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// What the host keeps of a pipe's bytes each way: a hello, a question, or a line that a kernel
/// printed is less, and what is more waits until it is read.
const KEPT: u32 = 4096;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle().cast()
}

/// An event that stays set until it is reset, or until what it is given to begins.
pub fn event() -> io::Result<OwnedHandle> {
    // SAFETY: an event of this process alone, owned by what is given back.
    unsafe {
        let event = CreateEventW(null(), 1, 0, null());
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(event.cast()))
    }
}

pub fn set(event: &OwnedHandle) {
    // SAFETY: an event that is there.
    unsafe { SetEvent(raw(event)) };
}

/// Waits until one of `events` is set, and says which. The first that is counts.
pub fn first_of(events: &[HANDLE]) -> io::Result<usize> {
    // SAFETY: handles that the caller has.
    let which =
        unsafe { WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, INFINITE) };
    match which.wrapping_sub(WAIT_OBJECT_0) as usize {
        which if which < events.len() => Ok(which),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Who may open a pipe, as the host writes it down.
pub struct Allowed(*mut core::ffi::c_void);

// SAFETY: it is only read, by calls that may run on any thread.
unsafe impl Send for Allowed {}
// SAFETY: as above.
unsafe impl Sync for Allowed {}

impl Allowed {
    pub fn new(rules: &str) -> io::Result<Self> {
        let mut made = null_mut();
        // SAFETY: the text ends with a zero, and what is made is freed when this is dropped.
        let done = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(rules).as_ptr(),
                SDDL_REVISION_1,
                &mut made,
                null_mut(),
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(made))
    }
}

impl Drop for Allowed {
    fn drop(&mut self) {
        // SAFETY: made by the host for this value, and freed once.
        unsafe { LocalFree(self.0.cast()) };
    }
}

/// An end of a pipe.
pub struct Pipe {
    handle: OwnedHandle,
    /// What says that a read, or a write, is over. Held during one.
    reads: Mutex<OwnedHandle>,
    writes: Mutex<OwnedHandle>,
}

impl Pipe {
    /// `handle` is an end that was made or opened for overlapped use.
    pub fn new(handle: OwnedHandle) -> io::Result<Self> {
        Ok(Self {
            handle,
            reads: Mutex::new(event()?),
            writes: Mutex::new(event()?),
        })
    }

    /// An end of the pipe `name` for the next program that opens it. The `first` is refused when
    /// somebody else has such a pipe.
    pub fn listen(name: &str, allowed: Option<&Allowed>, first: bool) -> io::Result<Self> {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: allowed.map_or(null_mut(), |allowed| allowed.0),
            bInheritHandle: 0,
        };
        let only = if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        // SAFETY: the name ends with a zero, and the rules outlive the call.
        unsafe {
            let pipe = CreateNamedPipeW(
                wide(name).as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | only,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                KEPT,
                KEPT,
                0,
                &attributes,
            );
            if pipe == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Self::new(OwnedHandle::from_raw_handle(pipe.cast()))
        }
    }

    /// An end to read from, and one for a program to write to as to a file.
    pub fn pair(name: &str) -> io::Result<(Self, OwnedHandle)> {
        let ours = Self::listen(name, None, true)?;
        // SAFETY: the name ends with a zero, and what is opened is owned by what is given back.
        unsafe {
            let theirs = CreateFileW(
                wide(name).as_ptr(),
                FILE_GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if theirs == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok((ours, OwnedHandle::from_raw_handle(theirs.cast())))
        }
    }

    pub fn into_handle(self) -> OwnedHandle {
        self.handle
    }

    /// The process at the other end.
    pub fn client(&self) -> io::Result<u32> {
        let mut id = 0;
        // SAFETY: a pipe, and a number to write.
        if unsafe { GetNamedPipeClientProcessId(raw(&self.handle), &mut id) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(id)
    }

    /// How many bytes wait to be read.
    pub fn waiting(&self) -> usize {
        let mut waiting = 0;
        // SAFETY: a pipe, and a number to write.
        let asked = unsafe {
            PeekNamedPipe(
                raw(&self.handle),
                null_mut(),
                0,
                null_mut(),
                &mut waiting,
                null_mut(),
            )
        };
        if asked == 0 {
            0
        } else {
            waiting as usize
        }
    }

    /// Does one read or write and waits for its end.
    fn whole(
        &self,
        event: &Mutex<OwnedHandle>,
        begin: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> io::Result<usize> {
        let event = event.lock().unwrap_or_else(|held| held.into_inner());
        // SAFETY: zeros are what it begins as.
        let mut under: OVERLAPPED = unsafe { std::mem::zeroed() };
        under.hEvent = raw(&event);
        let mut count = 0;
        // SAFETY: what is under way is over before this returns, so `under` and the bytes that
        // `begin` gave stay until then.
        unsafe {
            if begin(raw(&self.handle), &mut under) == 0 && GetLastError() != ERROR_IO_PENDING {
                return Err(io::Error::last_os_error());
            }
            if GetOverlappedResult(raw(&self.handle), &under, &mut count, 1) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(count as usize)
    }

    /// Waits until there are bytes to read. An error when there will be none any more.
    pub fn readable(&self) -> io::Result<()> {
        // SAFETY: a read of no bytes, which ends when some are there.
        let read = |handle, under: *mut OVERLAPPED| unsafe {
            ReadFile(handle, null_mut(), 0, null_mut(), under)
        };
        self.whole(&self.reads, read).map(|_| ())
    }
}

/// Reading and writing need the pipe alone for themselves only against another of their kind.
impl Read for &Pipe {
    fn read(&mut self, room: &mut [u8]) -> io::Result<usize> {
        let len = u32::try_from(room.len()).unwrap_or(u32::MAX);
        // SAFETY: room for the bytes asked for.
        let read = |handle, under: *mut OVERLAPPED| unsafe {
            ReadFile(handle, room.as_mut_ptr(), len, null_mut(), under)
        };
        match self.whole(&self.reads, read) {
            Err(error) if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
            read => read,
        }
    }
}

impl Write for &Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        // SAFETY: the bytes are there for the call.
        let write = |handle, under: *mut OVERLAPPED| unsafe {
            WriteFile(handle, bytes.as_ptr(), len, null_mut(), under)
        };
        self.whole(&self.writes, write)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Something on a pipe that is waited for among other things.
pub struct Under<'a> {
    pipe: &'a Pipe,
    /// Where the host has it, so they stay in place. They are the host's until it is over.
    state: Box<OVERLAPPED>,
    room: Box<[u8]>,
    event: OwnedHandle,
    over: bool,
}

impl<'a> Under<'a> {
    fn begin(
        pipe: &'a Pipe,
        room: usize,
        begin: impl FnOnce(HANDLE, *mut u8, *mut OVERLAPPED) -> i32,
    ) -> io::Result<Self> {
        let event = event()?;
        // SAFETY: zeros are what it begins as.
        let mut state: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
        state.hEvent = raw(&event);
        let mut this = Self {
            pipe,
            state,
            room: vec![0; room].into_boxed_slice(),
            event,
            over: false,
        };
        let begun = begin(raw(&pipe.handle), this.room.as_mut_ptr(), &mut *this.state);
        // SAFETY: reads this thread's last error.
        match (begun, unsafe { GetLastError() }) {
            (0, ERROR_IO_PENDING) => {}
            // A program was there already, or was and went: reading says which.
            (0, ERROR_PIPE_CONNECTED | ERROR_NO_DATA) => {
                this.over = true;
                set(&this.event);
            }
            (0, _) => {
                this.over = true;
                return Err(io::Error::last_os_error());
            }
            _ => {}
        }
        Ok(this)
    }

    /// Waits for a program to open the pipe.
    pub fn connect(pipe: &'a Pipe) -> io::Result<Self> {
        // SAFETY: the state stays until it is over.
        Self::begin(pipe, 0, |handle, _, under| unsafe {
            ConnectNamedPipe(handle, under)
        })
    }

    /// Reads at most `len` bytes.
    pub fn read(pipe: &'a Pipe, len: usize) -> io::Result<Self> {
        // SAFETY: the room and the state stay until it is over.
        Self::begin(pipe, len, |handle, room, under| unsafe {
            ReadFile(handle, room, len as u32, null_mut(), under)
        })
    }

    /// What is set when it is over.
    pub fn event(&self) -> HANDLE {
        raw(&self.event)
    }

    /// Waits for its end, and gives what was read.
    pub fn finish(&mut self) -> io::Result<&[u8]> {
        if self.over {
            return Ok(&[]);
        }
        let mut count = 0;
        // SAFETY: what was begun with this state.
        let done =
            unsafe { GetOverlappedResult(raw(&self.pipe.handle), &*self.state, &mut count, 1) };
        self.over = true;
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(&self.room[..count as usize])
    }
}

impl Drop for Under<'_> {
    fn drop(&mut self) {
        if !self.over {
            // SAFETY: what was begun with this state. The memory goes once it is over.
            unsafe { CancelIoEx(raw(&self.pipe.handle), &*self.state) };
            let _ = self.finish();
        }
    }
}
