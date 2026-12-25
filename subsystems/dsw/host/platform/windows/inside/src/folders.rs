//! A folder of the host's system together with what the app put there: one list of names for the
//! program that reads it, the app's own first.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::Foundation::HANDLE;

use crate::files::{NtCreateFile, NtQueryAttributesFile};
use crate::hook::{in_front, Hook};
use crate::nt::{self, done, Basic, Object, Outcome, Status, Text};

/// The host's folder that goes with an open folder of the app's, and how far a reader is.
struct Joined {
    host: usize,
    /// The app's names were all read.
    own_read: bool,
    /// The reader got a name of the app's.
    found: bool,
}

/// By the handle of the app's folder.
static JOINED: Mutex<BTreeMap<usize, Joined>> = Mutex::new(BTreeMap::new());
/// How many there are, so that closing any other handle costs one look at a number.
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Has whoever lists the app's folder `own` see the host's folder `asked` names too.
///
/// # Safety
///
/// `own` was just opened, and `asked` is a good name.
pub unsafe fn join_host(own: HANDLE, asked: *const Object) {
    const LIST: u32 = 0x1;
    const SYNCHRONIZE: u32 = 0x10_0000;
    const OPEN: u32 = 1;
    const FOLDER_WAITS: u32 = 0x21;
    let mut host = std::ptr::null_mut();
    let mut outcome = Outcome::NONE;
    // SAFETY: all pointers outlive the call.
    let status = unsafe {
        NtCreateFile::real(
            &mut host,
            LIST | SYNCHRONIZE,
            asked,
            &mut outcome,
            std::ptr::null(),
            0,
            7,
            OPEN,
            FOLDER_WAITS,
            std::ptr::null(),
            0,
        )
    };
    // The host may have no such folder: then the app's is all there is.
    if !done(status) {
        return;
    }
    let joined = Joined {
        host: host as usize,
        own_read: false,
        found: false,
    };
    let before = JOINED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(own as usize, joined);
    match before {
        // SAFETY: a handle of this library whose folder is gone.
        Some(before) => unsafe {
            NtClose::real(before.host as HANDLE);
        },
        None => {
            COUNT.fetch_add(1, Ordering::Release);
        }
    }
}

/// What a reader asks for.
#[derive(Clone, Copy)]
struct Reading {
    event: HANDLE,
    routine: *const c_void,
    context: *const c_void,
    outcome: *mut Outcome,
    out: *mut c_void,
    length: u32,
    class: u32,
    pattern: *const Text,
}

/// Where the length of the name and the name are in an entry of a list of the kind `class`; the
/// distance to the next entry is at the start of each.
fn layout(class: u32) -> Option<(usize, usize)> {
    Some(match class {
        1 => (60, 64),
        2 => (60, 68),
        3 => (60, 94),
        12 => (8, 12),
        37 => (60, 104),
        38 => (60, 80),
        60 => (60, 88),
        63 => (60, 114),
        _ => return None,
    })
}

/// Reads the folder `folder`: with `read`, which calls the kernel for a handle and says whether to
/// begin again.
unsafe fn list(
    folder: HANDLE,
    begins: bool,
    reading: Reading,
    read: impl Fn(HANDLE, bool) -> Status,
) -> Status {
    let Some(layout) = (COUNT.load(Ordering::Acquire) != 0)
        .then(|| layout(reading.class))
        .flatten()
    else {
        return read(folder, begins);
    };
    let (host, own_read, found) = {
        let mut joined = JOINED.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(joined) = joined.get_mut(&(folder as usize)) else {
            drop(joined);
            return read(folder, begins);
        };
        if begins {
            joined.own_read = false;
            joined.found = false;
        }
        (joined.host as HANDLE, joined.own_read, joined.found)
    };
    let mut host_begins = false;
    if !own_read {
        let status = read(folder, begins);
        let ended = matches!(status, nt::NO_MORE_FILES | nt::NO_SUCH_FILE);
        let mut joined = JOINED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(joined) = joined.get_mut(&(folder as usize)) {
            joined.own_read = ended;
            joined.found |= done(status);
        }
        if !ended {
            return status;
        }
        host_begins = true;
    }
    loop {
        let status = read(host, host_begins);
        host_begins = false;
        if status == nt::NO_SUCH_FILE && found {
            return nt::NO_MORE_FILES;
        }
        if status != nt::SUCCESS {
            return status;
        }
        // SAFETY: the kernel wrote a list of this kind into the caller's room.
        if unsafe { without_own(folder, reading, layout) } {
            return status;
        }
    }
}

/// Takes the names the app's folder `own` has out of the list that was read of the host's. `false`
/// when none is left.
unsafe fn without_own(own: HANDLE, reading: Reading, layout: (usize, usize)) -> bool {
    // SAFETY: each entry says where the next begins, and all are in the caller's room.
    unsafe {
        let start = reading.out.cast::<u8>();
        let mut end = (*reading.outcome).information.min(reading.length as usize);
        let number = |at: usize| start.add(at).cast::<u32>().read_unaligned() as usize;
        let (mut before, mut at): (Option<usize>, usize) = (None, 0);
        loop {
            let next = number(at);
            let name = start.add(at + layout.1).cast::<u16>();
            if !has(own, name, number(at + layout.0)) {
                if next == 0 {
                    break;
                }
                before = Some(at);
                at += next;
                continue;
            }
            if next != 0 {
                // What follows moves here, and says itself how far each entry is from the next.
                std::ptr::copy(start.add(at + next), start.add(at), end - at - next);
                end -= next;
                continue;
            }
            // The last one: the list ends with the one before.
            let Some(before) = before else {
                return false;
            };
            start.add(before).cast::<u32>().write_unaligned(0);
            end = at;
            break;
        }
        (*reading.outcome).information = end;
        true
    }
}

/// Whether the app's folder `own` has something of this name. The two names every folder has, for
/// itself and the one above, were read there too.
unsafe fn has(own: HANDLE, name: *const u16, length: usize) -> bool {
    // SAFETY: the name is as long as the kernel said.
    unsafe {
        let letters = std::slice::from_raw_parts(name, length / 2);
        let dot = u16::from(b'.');
        if letters == [dot] || letters == [dot, dot] {
            return true;
        }
        let text = Text {
            length: length as u16,
            room: length as u16,
            letters: name.cast_mut(),
        };
        let object = Object {
            length: size_of::<Object>() as u32,
            root: own,
            name: &text,
            attributes: nt::ANY_CASE,
            security: std::ptr::null(),
            quality: std::ptr::null(),
        };
        let mut basic = Basic::default();
        done(NtQueryAttributesFile::real(&object, &mut basic))
    }
}

pub static HOOKS: [&Hook; 3] = [
    &NtQueryDirectoryFile::HOOK,
    &NtQueryDirectoryFileEx::HOOK,
    &NtClose::HOOK,
];

/// The reader begins at the first name again, and gets one name at a time.
const BEGIN: u32 = 1;

in_front! {
    fn NtQueryDirectoryFile(
        folder: HANDLE,
        event: HANDLE,
        routine: *const c_void,
        context: *const c_void,
        outcome: *mut Outcome,
        out: *mut c_void,
        length: u32,
        class: u32,
        one: u8,
        pattern: *const Text,
        begins: u8,
    ) -> Status {
        let reading = Reading { event, routine, context, outcome, out, length, class, pattern };
        // SAFETY: the caller's own arguments.
        unsafe {
            list(folder, begins != 0, reading, |folder, begins| {
                real(
                    folder,
                    reading.event,
                    reading.routine,
                    reading.context,
                    reading.outcome,
                    reading.out,
                    reading.length,
                    reading.class,
                    one,
                    reading.pattern,
                    u8::from(begins),
                )
            })
        }
    }

    fn NtQueryDirectoryFileEx(
        folder: HANDLE,
        event: HANDLE,
        routine: *const c_void,
        context: *const c_void,
        outcome: *mut Outcome,
        out: *mut c_void,
        length: u32,
        class: u32,
        flags: u32,
        pattern: *const Text,
    ) -> Status {
        let reading = Reading { event, routine, context, outcome, out, length, class, pattern };
        // SAFETY: the caller's own arguments.
        unsafe {
            list(folder, flags & BEGIN != 0, reading, |folder, begins| {
                real(
                    folder,
                    reading.event,
                    reading.routine,
                    reading.context,
                    reading.outcome,
                    reading.out,
                    reading.length,
                    reading.class,
                    flags & !BEGIN | if begins { BEGIN } else { 0 },
                    reading.pattern,
                )
            })
        }
    }

    fn NtClose(handle: HANDLE) -> Status {
        if COUNT.load(Ordering::Acquire) != 0 {
            let joined = JOINED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(handle as usize));
            if let Some(joined) = joined {
                COUNT.fetch_sub(1, Ordering::Release);
                // SAFETY: a handle of this library, which nobody else has.
                unsafe { real(joined.host as HANDLE) };
            }
        }
        // SAFETY: the caller's own handle.
        unsafe { real(handle) }
    }
}
