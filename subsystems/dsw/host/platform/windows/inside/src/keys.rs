//! Keys and values of the registry. What a program writes is under the app's own key. What it
//! reads comes from there, and from the host's key of the same name where that shows and the app
//! has nothing of its own.
//!
//! Nothing is remembered of an open key: a handle is the kernel's, and the kernel says its name.

use std::ffi::c_void;
use std::sync::{Mutex, PoisonError};

use dsw_view::keys::Key;
use dsw_view::paths::join;
use dsw_view::told::Told;
use windows_sys::Win32::Foundation::HANDLE;

use crate::folders::NtClose;
use crate::hook::{as_they_are, in_front, Hook};
use crate::nt::{self, done, is_missing, Name, Object, Status, Text};
use crate::{told, NARROW};

const QUERY_VALUE: u32 = 0x1;
const SET_VALUE: u32 = 0x2;
const CREATE_SUB_KEY: u32 = 0x4;
/// The view of the registry a program asks for: that of 64 bits, or of 32.
const WIDE_VIEW: u32 = 0x100;
const NARROW_VIEW: u32 = 0x200;
/// Reading a key (`KEY_READ`).
const READ: u32 = 0x2_0019;
/// Any right by which a key is changed.
const CHANGES: u32 = SET_VALUE
    | CREATE_SUB_KEY
    | 0x1_0000
    | 0x4_0000
    | 0x8_0000
    | dsw_view::wire::access::MAXIMUM_ALLOWED
    | dsw_view::wire::access::GENERIC_ALL
    | dsw_view::wire::access::GENERIC_WRITE;

/// A key that is gone when the host stops (`REG_OPTION_VOLATILE`).
const VOLATILE: u32 = 1;
/// A key that is a link to another.
const IS_LINK: u32 = 2;

const CREATED: u32 = 1;
const OPENED: u32 = 2;

/// What is asked of a key (`KEY_INFORMATION_CLASS`) or a value.
const BASIC: u32 = 0;
const FULL: u32 = 2;
const NAME: u32 = 3;
const CACHED: u32 = 4;

/// The kernel's name of an open key.
unsafe fn path_of(key: HANDLE) -> Option<String> {
    let mut room = [0u32; 256];
    let mut longer;
    let mut room: &mut [u32] = &mut room;
    loop {
        let mut needed = 0;
        // SAFETY: the room is as long as said.
        let status = unsafe {
            NtQueryKey::real(
                key,
                NAME,
                room.as_mut_ptr().cast(),
                (room.len() * 4) as u32,
                &mut needed,
            )
        };
        if done(status) {
            // The length of the name, and the name.
            let length = room[0] as usize;
            // SAFETY: the kernel wrote that much.
            let name = unsafe {
                std::slice::from_raw_parts(room.as_ptr().add(1).cast::<u16>(), length / 2)
            };
            return String::from_utf16(name).ok();
        }
        let needed = (needed as usize).div_ceil(4);
        if needed <= room.len() {
            return None;
        }
        longer = vec![0; needed];
        room = &mut longer;
    }
}

/// The key `asked` names for a program that asks for it with `access`.
unsafe fn named(told: &Told, asked: *const Object, access: u32) -> Option<Key> {
    if asked.is_null() {
        return None;
    }
    // SAFETY: the caller's structure, whose pointers are good or null.
    let path = unsafe {
        let name = (*asked).name;
        let name = if name.is_null() {
            String::new()
        } else {
            (*name).read()?
        };
        if (*asked).root.is_null() {
            name
        } else {
            join(&path_of((*asked).root)?, &name)
        }
    };
    let narrow = access & NARROW_VIEW != 0 || NARROW && access & WIDE_VIEW == 0;
    told.key(&path, narrow)
}

/// Opens the app's own key.
unsafe fn open_own(
    key: &Key,
    out: *mut HANDLE,
    access: u32,
    asked: *const Object,
    options: u32,
) -> Status {
    // SAFETY: the caller's pointers.
    unsafe {
        match Name::new(&key.own, asked) {
            Some(name) => NtOpenKeyEx::real(
                out,
                access & !(WIDE_VIEW | NARROW_VIEW),
                name.object(),
                options,
            ),
            None => nt::NAME_TOO_LONG,
        }
    }
}

/// Opens the host's key of the same name to read it.
unsafe fn open_host(key: &Key, access: u32) -> Option<Open> {
    if !key.shows {
        return None;
    }
    let mut handle = std::ptr::null_mut();
    // SAFETY: the name is written out for the view of 64 bits, and outlives the call.
    unsafe {
        let name = Name::new(&key.seen, std::ptr::null())?;
        done(NtOpenKeyEx::real(
            &mut handle,
            access | WIDE_VIEW,
            name.object(),
            0,
        ))
        .then_some(Open(handle))
    }
}

/// A key this library opened for itself.
struct Open(HANDLE);

// SAFETY: a handle of the kernel, which any thread may use.
unsafe impl Send for Open {}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: the handle is this value's own.
        unsafe { NtClose::real(self.0) };
    }
}

/// Makes the app's own key, and those above it that it does not have yet. `Ok` with whether it
/// was made or there.
unsafe fn make(
    told: &Told,
    key: &Key,
    out: *mut HANDLE,
    access: u32,
    asked: *const Object,
    class: *const Text,
    options: u32,
) -> Result<u32, Status> {
    let access = access & !(WIDE_VIEW | NARROW_VIEW);
    let mut found = 0;
    // SAFETY: the caller's pointers, and names that outlive the calls.
    unsafe {
        let name = Name::new(&key.own, asked).ok_or(nt::NAME_TOO_LONG)?;
        let mut create =
            || NtCreateKey::real(out, access, name.object(), 0, class, options, &mut found);
        let mut status = create();
        if is_missing(status) {
            let mut end = told.keys.len();
            while let Some(next) = key.own.get(end + 1..).and_then(|rest| rest.find('\\')) {
                end += 1 + next;
                let above =
                    Name::new(&key.own[..end], std::ptr::null()).ok_or(nt::NAME_TOO_LONG)?;
                let mut handle = std::ptr::null_mut();
                let status = NtCreateKey::real(
                    &mut handle,
                    CREATE_SUB_KEY,
                    above.object(),
                    0,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                );
                if !done(status) {
                    return Err(status);
                }
                NtClose::real(handle);
            }
            status = create();
        }
        if done(status) {
            Ok(found)
        } else {
            Err(status)
        }
    }
}

/// Opens a key that is there, of the app or of the host.
unsafe fn open(out: *mut HANDLE, access: u32, asked: *const Object, options: u32) -> Status {
    // SAFETY: the caller's own arguments.
    unsafe {
        let host = || NtOpenKeyEx::real(out, access, asked, options);
        let Some(told) = told() else {
            return host();
        };
        let Some(key) = named(told, asked, access) else {
            return host();
        };
        let status = open_own(&key, out, access, asked, options);
        if !is_missing(status) {
            return status;
        }
        if access & CHANGES == 0 {
            if !key.shows {
                return nt::NAME_NOT_FOUND;
            }
            let access = access & !NARROW_VIEW | WIDE_VIEW;
            return match Name::new(&key.seen, asked) {
                Some(name) => match NtOpenKeyEx::real(out, access, name.object(), options) {
                    // The kernel does not let the app into every key of its user, and a key that
                    // is refused would look like one that is there.
                    nt::ACCESS_DENIED => nt::NAME_NOT_FOUND,
                    status => status,
                },
                None => nt::NAME_TOO_LONG,
            };
        }
        if open_host(&key, READ).is_none() {
            return nt::NAME_NOT_FOUND;
        }
        // The program means to change it, so the app gets a key of its own there.
        match make(told, &key, out, access, asked, std::ptr::null(), 0) {
            Ok(_) => nt::SUCCESS,
            Err(status) => status,
        }
    }
}

/// The host's key that goes with the open `key` of the app's; `None` for any other key.
unsafe fn behind(key: HANDLE) -> Option<Key> {
    let told = told()?;
    // SAFETY: the caller's handle.
    let path = unsafe { path_of(key) }?;
    if !told.is_own_key(&path) {
        return None;
    }
    // The place of 32-bit programs is written out in the name already.
    told.key(&path, false).filter(|key| key.shows)
}

/// Which entries of a key are gone through.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Keys,
    Values,
}

/// How many a key has.
unsafe fn count(key: HANDLE, kind: Kind) -> Option<u32> {
    let mut full = Full::default();
    let mut needed = 0;
    // SAFETY: the structure is as long as said. The class after it may be cut off.
    let status = unsafe {
        NtQueryKey::real(
            key,
            FULL,
            (&raw mut full).cast(),
            size_of::<Full>() as u32,
            &mut needed,
        )
    };
    (done(status) || status == nt::BUFFER_OVERFLOW).then_some(match kind {
        Kind::Keys => full.keys,
        Kind::Values => full.values,
    })
}

/// `KEY_FULL_INFORMATION`, without the class at its end.
#[repr(C)]
#[derive(Default)]
struct Full {
    written: i64,
    title: u32,
    class_at: u32,
    class_length: u32,
    keys: u32,
    longest_key: u32,
    longest_class: u32,
    values: u32,
    longest_value: u32,
    longest_data: u32,
    class: u32,
}

/// `KEY_CACHED_INFORMATION`.
#[repr(C)]
struct Cached {
    written: i64,
    title: u32,
    keys: u32,
    longest_key: u32,
    values: u32,
    longest_value: u32,
    longest_data: u32,
    name_length: u32,
}

unsafe fn entry(
    key: HANDLE,
    kind: Kind,
    index: u32,
    class: u32,
    out: *mut c_void,
    length: u32,
    needed: *mut u32,
) -> Status {
    // SAFETY: the caller's pointers.
    unsafe {
        match kind {
            Kind::Keys => NtEnumerateKey::real(key, index, class, out, length, needed),
            Kind::Values => NtEnumerateValueKey::real(key, index, class, out, length, needed),
        }
    }
}

/// The name of the entry `index` of `key`.
unsafe fn entry_name(key: HANDLE, kind: Kind, index: u32) -> Result<Vec<u16>, Status> {
    // Both basic structures are 16 bytes and 12 long before the name, whose length is the last
    // number before it.
    let head = match kind {
        Kind::Keys => 16,
        Kind::Values => 12,
    };
    let mut room = vec![0u64; 72];
    loop {
        let mut needed = 0;
        // SAFETY: the room is as long as said.
        let status = unsafe {
            entry(
                key,
                kind,
                index,
                BASIC,
                room.as_mut_ptr().cast(),
                (room.len() * 8) as u32,
                &mut needed,
            )
        };
        if done(status) {
            let start = room.as_ptr().cast::<u8>();
            // SAFETY: the kernel wrote the structure and the name.
            return Ok(unsafe {
                let length = start.add(head - 4).cast::<u32>().read() as usize;
                std::slice::from_raw_parts(start.add(head).cast::<u16>(), length / 2).to_vec()
            });
        }
        let needed = (needed as usize).div_ceil(8);
        if !matches!(status, nt::BUFFER_OVERFLOW | nt::BUFFER_TOO_SMALL) || needed <= room.len() {
            return Err(status);
        }
        room = vec![0; needed];
    }
}

/// Whether the open `key` has an entry of this name.
unsafe fn has(key: HANDLE, kind: Kind, name: &[u16]) -> bool {
    let text = Text {
        length: (name.len() * 2) as u16,
        room: (name.len() * 2) as u16,
        letters: name.as_ptr().cast_mut(),
    };
    // SAFETY: all pointers outlive the calls.
    unsafe {
        match kind {
            Kind::Values => {
                let (mut room, mut needed) = ([0u32; 4], 0);
                let status = NtQueryValueKey::real(
                    key,
                    &text,
                    BASIC,
                    room.as_mut_ptr().cast(),
                    size_of_val(&room) as u32,
                    &mut needed,
                );
                !is_missing(status)
            }
            Kind::Keys => {
                let object = Object {
                    length: size_of::<Object>() as u32,
                    root: key,
                    name: &text,
                    attributes: nt::ANY_CASE,
                    security: std::ptr::null(),
                    quality: std::ptr::null(),
                };
                let mut handle = std::ptr::null_mut();
                let status = NtOpenKeyEx::real(&mut handle, QUERY_VALUE, &object, 0);
                if done(status) {
                    NtClose::real(handle);
                }
                !is_missing(status)
            }
        }
    }
}

/// Whether the entry `name` of the host's key `key` shows to the app that has `own` open.
unsafe fn adds(told: &Told, key: &Key, own: HANDLE, kind: Kind, name: &[u16]) -> bool {
    if kind == Kind::Keys {
        let Ok(name) = String::from_utf16(name) else {
            return false;
        };
        if !told
            .key(&join(&key.seen, &name), false)
            .is_some_and(|key| key.shows)
        {
            return false;
        }
    }
    // SAFETY: the caller's handle.
    unsafe { !has(own, kind, name) }
}

/// Where the last reader of a key was among the host's entries. A program goes through a key from
/// its first entry to its last, and each would otherwise be looked for from the first one on.
struct Reader {
    path: String,
    kind: Kind,
    host: Open,
    /// The host's entry to look at next, and how many before it show.
    at: u32,
    shown: u32,
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);

/// Gives the entry `index` of a key: the app's own first, then those the host adds.
unsafe fn enumerate(
    own: HANDLE,
    kind: Kind,
    index: u32,
    class: u32,
    out: *mut c_void,
    length: u32,
    needed: *mut u32,
) -> Status {
    // SAFETY: the caller's own arguments.
    unsafe {
        let status = entry(own, kind, index, class, out, length, needed);
        if status != nt::NO_MORE_ENTRIES {
            return status;
        }
        let (Some(told), Some(key), Some(count)) = (told(), behind(own), count(own, kind)) else {
            return status;
        };
        let wanted = index.saturating_sub(count);
        let mut kept = READER.lock().unwrap_or_else(PoisonError::into_inner);
        let goes_on = kept.as_ref().is_some_and(|reader| {
            reader.kind == kind && reader.path == key.seen && reader.shown <= wanted
        });
        if !goes_on {
            let Some(host) = open_host(&key, READ) else {
                return status;
            };
            *kept = Some(Reader {
                path: key.seen.clone(),
                kind,
                host,
                at: 0,
                shown: 0,
            });
        }
        let Some(reader) = kept.as_mut() else {
            return status;
        };
        loop {
            let name = match entry_name(reader.host.0, kind, reader.at) {
                Ok(name) => name,
                Err(status) => {
                    // The end: nobody needs the host's key any more.
                    *kept = None;
                    return status;
                }
            };
            if adds(told, &key, own, kind, &name) {
                if reader.shown == wanted {
                    return entry(reader.host.0, kind, reader.at, class, out, length, needed);
                }
                reader.shown += 1;
            }
            reader.at += 1;
        }
    }
}

/// How many entries the host adds to a key of the app's, and how long the longest name and value
/// among all the host's are.
struct Added {
    keys: u32,
    values: u32,
    host: Full,
}

unsafe fn added(own: HANDLE) -> Option<Added> {
    // SAFETY: the caller's handle, and one opened here.
    unsafe {
        let told = told()?;
        let key = behind(own)?;
        let host = open_host(&key, READ)?;
        let mut full = Full::default();
        let mut needed = 0;
        let status = NtQueryKey::real(
            host.0,
            FULL,
            (&raw mut full).cast(),
            size_of::<Full>() as u32,
            &mut needed,
        );
        if !done(status) && status != nt::BUFFER_OVERFLOW {
            return None;
        }
        // Fewer are the app's than the host's, so the app's are gone through: what both have is
        // counted once. The host's keys that do not show are few and only in few places.
        let both = |kind| {
            (0..)
                .map_while(|index| entry_name(own, kind, index).ok())
                .filter(|name| has(host.0, kind, name))
                .count() as u32
        };
        let keys = if hides_some(told, &key) {
            (0..)
                .map_while(|index| entry_name(host.0, Kind::Keys, index).ok())
                .filter(|name| adds(told, &key, own, Kind::Keys, name))
                .count() as u32
        } else {
            full.keys.saturating_sub(both(Kind::Keys))
        };
        Some(Added {
            keys,
            values: full.values.saturating_sub(both(Kind::Values)),
            host: full,
        })
    }
}

/// Whether some key below `key` does not show though it does itself.
fn hides_some(told: &Told, key: &Key) -> bool {
    ["App", "Run", "Uninstall", "App Paths", "RunOnce"]
        .iter()
        .any(|name| {
            told.key(&join(&key.seen, name), false)
                .is_some_and(|below| !below.shows)
        })
}

/// Says a key's name as the program gave it.
unsafe fn say_name(key: HANDLE, out: *mut c_void, length: u32, needed: *mut u32) -> Option<Status> {
    let told = told()?;
    // SAFETY: the caller's own arguments.
    unsafe {
        let path = path_of(key)?;
        if !told.is_own_key(&path) {
            return None;
        }
        let name: Vec<u16> = told.key_seen(&path).encode_utf16().collect();
        let size = 4 + name.len() * 2;
        if !needed.is_null() {
            *needed = size as u32;
        }
        let Some(room) = (length as usize).checked_sub(4) else {
            return Some(nt::BUFFER_TOO_SMALL);
        };
        out.cast::<u32>().write_unaligned((name.len() * 2) as u32);
        std::ptr::copy_nonoverlapping(
            name.as_ptr().cast::<u8>(),
            out.cast::<u8>().add(4),
            room.min(name.len() * 2),
        );
        Some(if room < name.len() * 2 {
            nt::BUFFER_OVERFLOW
        } else {
            nt::SUCCESS
        })
    }
}

pub static HOOKS: [&Hook; 8] = [
    &NtOpenKey::HOOK,
    &NtOpenKeyEx::HOOK,
    &NtCreateKey::HOOK,
    &NtQueryKey::HOOK,
    &NtQueryValueKey::HOOK,
    &NtEnumerateKey::HOOK,
    &NtEnumerateValueKey::HOOK,
    &NtSetValueKey::HOOK,
];

in_front! {
    fn NtOpenKey(out: *mut HANDLE, access: u32, asked: *const Object) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe { open(out, access, asked, 0) }
    }

    fn NtOpenKeyEx(
        out: *mut HANDLE,
        access: u32,
        asked: *const Object,
        options: u32,
    ) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe { open(out, access, asked, options) }
    }

    fn NtCreateKey(
        out: *mut HANDLE,
        access: u32,
        asked: *const Object,
        title: u32,
        class: *const Text,
        options: u32,
        found: *mut u32,
    ) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe {
            let host = || real(out, access, asked, title, class, options, found);
            let Some(told) = told() else {
                return host();
            };
            let Some(key) = named(told, asked, access) else {
                return host();
            };
            if options & IS_LINK != 0 {
                return nt::ACCESS_DENIED;
            }
            // Copies of whole registries ask for rights no program of the sandbox has.
            let made = make(told, &key, out, access, asked, class, options & VOLATILE);
            match made {
                Ok(mut what) => {
                    if what == CREATED && open_host(&key, READ).is_some() {
                        what = OPENED;
                    }
                    if !found.is_null() {
                        *found = what;
                    }
                    nt::SUCCESS
                }
                Err(status) => status,
            }
        }
    }

    fn NtQueryKey(
        key: HANDLE,
        class: u32,
        out: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> Status {
        // SAFETY: the caller's own arguments; each structure is changed only when it was written
        // whole.
        unsafe {
            if class == NAME {
                if let Some(status) = say_name(key, out, length, needed) {
                    return status;
                }
            }
            let status = real(key, class, out, length, needed);
            let head = match class {
                FULL => std::mem::offset_of!(Full, class),
                CACHED => std::mem::offset_of!(Cached, name_length),
                _ => return status,
            };
            let written = done(status) || status == nt::BUFFER_OVERFLOW;
            if !written || (length as usize) < head {
                return status;
            }
            let Some(added) = added(key) else {
                return status;
            };
            let host = &added.host;
            if class == FULL {
                let full = out.cast::<Full>();
                (*full).keys += added.keys;
                (*full).values += added.values;
                (*full).longest_key = (*full).longest_key.max(host.longest_key);
                (*full).longest_value = (*full).longest_value.max(host.longest_value);
                (*full).longest_data = (*full).longest_data.max(host.longest_data);
            } else {
                let cached = out.cast::<Cached>();
                (*cached).keys += added.keys;
                (*cached).values += added.values;
                (*cached).longest_key = (*cached).longest_key.max(host.longest_key);
                (*cached).longest_value = (*cached).longest_value.max(host.longest_value);
                (*cached).longest_data = (*cached).longest_data.max(host.longest_data);
            }
            status
        }
    }

    fn NtQueryValueKey(
        key: HANDLE,
        name: *const Text,
        class: u32,
        out: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe {
            let status = real(key, name, class, out, length, needed);
            if status != nt::NAME_NOT_FOUND {
                return status;
            }
            match behind(key).and_then(|key| open_host(&key, QUERY_VALUE)) {
                Some(host) => real(host.0, name, class, out, length, needed),
                None => status,
            }
        }
    }

    fn NtEnumerateKey(
        key: HANDLE,
        index: u32,
        class: u32,
        out: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe { enumerate(key, Kind::Keys, index, class, out, length, needed) }
    }

    fn NtEnumerateValueKey(
        key: HANDLE,
        index: u32,
        class: u32,
        out: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe { enumerate(key, Kind::Values, index, class, out, length, needed) }
    }
}

as_they_are! {
    fn NtSetValueKey(
        key: HANDLE,
        name: *const Text,
        title: u32,
        kind: u32,
        data: *const c_void,
        size: u32,
    ) -> Status;
}

/// Writes `text` to the value `value` of the key the host's program listens to.
pub fn note(told: &Told, value: &str, text: &str) {
    let key = Key {
        seen: String::new(),
        own: told.notes.clone(),
        shows: false,
    };
    let mut handle = std::ptr::null_mut();
    let mut letters: Vec<u16> = value.encode_utf16().collect();
    let value = Text {
        length: (letters.len() * 2) as u16,
        room: (letters.len() * 2) as u16,
        letters: letters.as_mut_ptr(),
    };
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    const STRING: u32 = 1;
    // SAFETY: all pointers outlive the calls. The host's program made the key.
    unsafe {
        if done(open_own(&key, &mut handle, SET_VALUE, std::ptr::null(), 0)) {
            NtSetValueKey::real(
                handle,
                &value,
                0,
                STRING,
                text.as_ptr().cast(),
                (text.len() * 2) as u32,
            );
            NtClose::real(handle);
        }
    }
}
