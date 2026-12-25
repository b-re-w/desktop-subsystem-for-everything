//! Files, by name. A handle is the kernel's own, so reading, writing, locking and mapping a file
//! go on without this library.

use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::FromRawHandle;

use dsw_view::files::Place;
use dsw_view::paths::join;
use dsw_view::told::Told;
use dsw_view::wire::access as rights;
use windows_sys::Win32::Foundation::HANDLE;

use crate::hook::{as_they_are, in_front, Hook};
use crate::nt::{self, done, is_missing, Basic, Name, Object, Outcome, Rename, Status, Text};
use crate::{folders, offered, told, NARROW};

/// What a program asks when it opens or makes a file, with the kernel's own numbers.
pub struct Request {
    pub handle: *mut HANDLE,
    pub access: u32,
    pub asked: *const Object,
    pub outcome: *mut Outcome,
    pub size: *const i64,
    pub attributes: u32,
    pub share: u32,
    pub disposition: u32,
    pub options: u32,
    pub extended: *const c_void,
    pub extended_length: u32,
}

/// How a file is opened: replaced, only if it is there, only if it is not, or made when it is not.
const SUPERSEDE: u32 = 0;
const OPEN: u32 = 1;
const CREATE: u32 = 2;
const OPEN_OR_CREATE: u32 = 3;
const OVERWRITE: u32 = 4;
const OVERWRITE_OR_CREATE: u32 = 5;

const FOLDER: u32 = 0x1;
const WAITS: u32 = 0x20;
const FOR_BACKUP: u32 = 0x4000;
/// A path that ends in a link is the link itself.
const THE_LINK: u32 = 0x20_0000;

const GENERIC_READ: u32 = 0x8000_0000;
/// The rights by which a folder's names are read.
const LISTS: u32 = 0x1 | GENERIC_READ | rights::GENERIC_ALL | rights::MAXIMUM_ALLOWED;
const READ_ATTRIBUTES: u32 = 0x80;
const SYNCHRONIZE: u32 = 0x10_0000;
const SHARED_BY_ALL: u32 = 7;
const IS_FOLDER: u32 = 0x10;
const NORMAL: u32 = 0x80;

impl Request {
    /// A request to look at a file that is there.
    fn look(handle: *mut HANDLE, asked: *const Object, outcome: *mut Outcome) -> Request {
        Request {
            handle,
            access: READ_ATTRIBUTES | SYNCHRONIZE,
            asked,
            outcome,
            size: std::ptr::null(),
            attributes: 0,
            share: SHARED_BY_ALL,
            disposition: OPEN,
            options: WAITS | FOR_BACKUP | THE_LINK,
            extended: std::ptr::null(),
            extended_length: 0,
        }
    }

    /// Asks the kernel for the file `object` names.
    unsafe fn of_kernel(&self, object: *const Object) -> Status {
        // SAFETY: the caller's own pointers, or ones that outlive the request.
        unsafe {
            NtCreateFile::real(
                self.handle,
                self.access,
                object,
                self.outcome,
                self.size,
                self.attributes,
                self.share,
                self.disposition,
                self.options,
                self.extended,
                self.extended_length,
            )
        }
    }

    unsafe fn at(&self, path: &str) -> Status {
        // SAFETY: `asked` is the caller's structure.
        unsafe {
            match Name::file(path, self.asked) {
                Some(name) => self.of_kernel(name.object()),
                None => nt::NAME_TOO_LONG,
            }
        }
    }
}

/// The path with its drive of the open file `file`, or `None` for one that is on no drive.
pub unsafe fn path_of(told: &Told, file: HANDLE) -> Option<String> {
    /// The name of the kernel's object (`ObjectNameInformation`).
    const NAME: u32 = 1;
    let mut room = vec![0u64; 1024 / 8];
    loop {
        let mut needed = 0u32;
        // SAFETY: the room is as long as said, and aligned for the structure.
        let status = unsafe {
            NtQueryObject::real(
                file,
                NAME,
                room.as_mut_ptr().cast(),
                (room.len() * 8) as u32,
                &mut needed,
            )
        };
        if done(status) {
            // SAFETY: the kernel wrote the structure and the letters it points to.
            let name = unsafe { (*room.as_ptr().cast::<Text>()).read() }?;
            return told.on_a_drive(&name);
        }
        let needed = (needed as usize).div_ceil(8);
        if needed <= room.len() {
            return None;
        }
        room = vec![0; needed];
    }
}

/// What a program names.
struct Named {
    /// The path with its drive, as the program sees it.
    path: String,
    /// The same for the kernel, where the program named it from a folder of the app's: the host's
    /// file of that name is not below that folder.
    in_full: Option<Box<Name>>,
}

impl Named {
    /// The name the host's kernel knows the host's file by.
    fn of_host(&self, asked: *const Object) -> *const Object {
        self.in_full.as_ref().map_or(asked, |name| name.object())
    }
}

/// What `asked` names. `None` for what is no file of a drive, which the kernel answers for.
unsafe fn named(told: &Told, asked: *const Object) -> Option<Named> {
    if asked.is_null() {
        return None;
    }
    // SAFETY: the caller's structure, whose pointers are good or null.
    let (root, name) = unsafe {
        let name = (*asked).name;
        (
            (*asked).root,
            if name.is_null() {
                String::new()
            } else {
                (*name).read()?
            },
        )
    };
    let path = if root.is_null() {
        name.strip_prefix(r"\??\")?.to_owned()
    } else {
        // SAFETY: a handle the caller gave.
        join(&unsafe { path_of(told, root) }?, &name)
    };
    let mut letters = path.chars();
    if !letters.next()?.is_ascii_alphabetic() || letters.next() != Some(':') {
        return None;
    }
    let seen = told.seen(&path);
    let in_full = if seen == path {
        None
    } else {
        // SAFETY: the caller's structure.
        Some(unsafe { Name::file(&seen, asked) }?)
    };
    Some(Named {
        path: seen,
        in_full,
    })
}

/// Opens or makes a file.
unsafe fn open(request: &Request) -> Status {
    // SAFETY: everything in the request is the caller's, as the kernel asks it to be.
    unsafe {
        let Some(told) = told() else {
            return request.of_kernel(request.asked);
        };
        let Some(named) = named(told, request.asked) else {
            return request.of_kernel(request.asked);
        };
        let host = named.of_host(request.asked);
        match told.file(&named.path, NARROW) {
            Place::Host => request.of_kernel(request.asked),
            Place::Own(own) => request.at(&own),
            Place::System(own) => open_of_system(told, request, host, &named.path, &own),
            Place::Offered => offered::open(told, request, &named.path),
        }
    }
}

/// What is known of the file at `path`, looked up by the kernel under this very name.
///
/// # Safety
///
/// Called once the kernel's functions were taken.
pub unsafe fn attributes_at(path: &str) -> Result<u32, Status> {
    let mut basic = Basic::default();
    // SAFETY: the name and the structure outlive the call.
    let status = unsafe {
        let name = Name::file(path, std::ptr::null()).ok_or(nt::NAME_TOO_LONG)?;
        NtQueryAttributesFile::real(name.object(), &mut basic)
    };
    if done(status) {
        Ok(basic.attributes)
    } else {
        Err(status)
    }
}

/// Opens the file at `path` to look at it, by the kernel and under this very name.
///
/// # Safety
///
/// Called once the kernel's functions were taken.
pub unsafe fn open_to_look(path: &str) -> Result<File, Status> {
    let (mut handle, mut outcome) = (std::ptr::null_mut(), Outcome::NONE);
    // SAFETY: all pointers outlive the call, and the handle is the file's from then on.
    unsafe {
        let status = Request::look(&mut handle, std::ptr::null(), &mut outcome).at(path);
        if done(status) {
            Ok(File::from_raw_handle(handle))
        } else {
            Err(status)
        }
    }
}

/// Makes the file at `path` or empties it, under this very name, and keeps everybody else out of it
/// while it is open.
///
/// # Safety
///
/// As for [`open_to_look`].
pub unsafe fn new_file(path: &str) -> Result<File, Status> {
    let (mut handle, mut outcome) = (std::ptr::null_mut(), Outcome::NONE);
    // SAFETY: as there.
    unsafe {
        let request = Request {
            access: rights::GENERIC_WRITE | SYNCHRONIZE,
            attributes: NORMAL,
            share: 0,
            disposition: OVERWRITE_OR_CREATE,
            options: WAITS,
            ..Request::look(&mut handle, std::ptr::null(), &mut outcome)
        };
        let status = request.at(path);
        if done(status) {
            Ok(File::from_raw_handle(handle))
        } else {
            Err(status)
        }
    }
}

/// Makes the folders above `own`, a path below the folder `top`, which is there.
pub unsafe fn make_folders(top: &str, own: &str) {
    let mut end = top.len();
    while let Some(next) = own.get(end + 1..).and_then(|rest| rest.find('\\')) {
        end += 1 + next;
        let mut handle = std::ptr::null_mut();
        let mut outcome = Outcome::NONE;
        // SAFETY: all pointers outlive the call. A folder that cannot be made shows in what is
        // done in it next.
        unsafe {
            let Some(name) = Name::file(&own[..end], std::ptr::null()) else {
                return;
            };
            let request = Request {
                attributes: NORMAL,
                disposition: OPEN_OR_CREATE,
                options: FOLDER | WAITS,
                ..Request::look(&mut handle, std::ptr::null(), &mut outcome)
            };
            if done(request.of_kernel(name.object())) {
                folders::NtClose::real(handle);
            }
        }
    }
}

/// Opens or makes a file of the system's folder. The app's own comes first; what it changes of
/// the host's (`host`) becomes its own.
unsafe fn open_of_system(
    told: &Told,
    request: &Request,
    host: *const Object,
    path: &str,
    own: &str,
) -> Status {
    // SAFETY: as in `open`.
    unsafe {
        if let Ok(attributes) = attributes_at(own) {
            let status = request.at(own);
            let lists = attributes & IS_FOLDER != 0 && request.access & LISTS != 0;
            if done(status) && lists && request.disposition != CREATE {
                folders::join_host(*request.handle, host);
            }
            return status;
        }
        let changes = request.access & (rights::WRITE_DATA | rights::APPEND_DATA) != 0
            || request.access & (rights::GENERIC_WRITE | rights::GENERIC_ALL) != 0;
        if request.disposition == OPEN && !changes {
            return request.of_kernel(host);
        }
        match host_attributes(host) {
            Ok(attributes) if attributes & IS_FOLDER != 0 => request.of_kernel(host),
            Ok(_) => match request.disposition {
                CREATE => nt::NAME_COLLISION,
                SUPERSEDE | OVERWRITE | OVERWRITE_OR_CREATE => {
                    make_folders(&told.files, own);
                    Request {
                        disposition: OVERWRITE_OR_CREATE,
                        ..*request
                    }
                    .at(own)
                }
                _ if !changes => request.of_kernel(host),
                _ => {
                    make_folders(&told.files, own);
                    match copy(host, own) {
                        Ok(()) => request.at(own),
                        Err(status) => status,
                    }
                }
            },
            Err(status) if !is_missing(status) => status,
            Err(_) if matches!(request.disposition, OPEN | OVERWRITE) => nt::NAME_NOT_FOUND,
            Err(_) => {
                // A file is made in a folder that is there, of the host or of the app.
                let folder = path.rsplit_once('\\').map_or(path, |(folder, _)| folder);
                if matches!(attributes_at(folder), Ok(kind) if kind & IS_FOLDER != 0) {
                    make_folders(&told.files, own);
                }
                request.at(own)
            }
        }
    }
}

unsafe fn host_attributes(asked: *const Object) -> Result<u32, Status> {
    let mut basic = Basic::default();
    // SAFETY: the caller's structure, and one that outlives the call.
    let status = unsafe { NtQueryAttributesFile::real(asked, &mut basic) };
    if done(status) {
        Ok(basic.attributes)
    } else {
        Err(status)
    }
}

/// Copies the host's file `asked` names to `own`.
unsafe fn copy(asked: *const Object, own: &str) -> Result<(), Status> {
    // SAFETY: each handle that was opened is owned by one file from then on.
    unsafe {
        let (mut handle, mut outcome) = (std::ptr::null_mut(), Outcome::NONE);
        let request = Request {
            access: GENERIC_READ | SYNCHRONIZE,
            options: WAITS,
            ..Request::look(&mut handle, asked, &mut outcome)
        };
        let status = request.of_kernel(asked);
        if !done(status) {
            return Err(status);
        }
        let mut from = File::from_raw_handle(handle);
        let mut to = new_file(own)?;
        std::io::copy(&mut from, &mut to).map_or(Err(nt::ACCESS_DENIED), |_| Ok(()))
    }
}

/// Answers a question about a file by name: `ask` puts it to the kernel for a name, and `of_open`
/// for a file that is open.
unsafe fn look(
    asked: *const Object,
    ask: impl Fn(*const Object) -> Status,
    of_open: impl Fn(HANDLE) -> Status,
) -> Status {
    // SAFETY: the caller's structure, and handles opened here.
    unsafe {
        let Some(told) = told() else {
            return ask(asked);
        };
        let Some(named) = named(told, asked) else {
            return ask(asked);
        };
        let own = |own: &str| match Name::file(own, asked) {
            Some(name) => ask(name.object()),
            None => nt::NAME_TOO_LONG,
        };
        match told.file(&named.path, NARROW) {
            Place::Host => ask(asked),
            Place::Own(path) => own(&path),
            Place::System(path) => match own(&path) {
                status if is_missing(status) => ask(named.of_host(asked)),
                status => status,
            },
            Place::Offered => {
                let (mut handle, mut outcome) = (std::ptr::null_mut(), Outcome::NONE);
                let request = Request::look(&mut handle, asked, &mut outcome);
                let status = offered::open(told, &request, &named.path);
                if !done(status) {
                    return status;
                }
                let status = of_open(handle);
                folders::NtClose::real(handle);
                status
            }
        }
    }
}

unsafe fn of_open(file: HANDLE, out: *mut c_void, length: u32, class: u32) -> Status {
    let mut outcome = Outcome::NONE;
    // SAFETY: the caller's room, as long as it says.
    unsafe { NtQueryInformationFile::real(file, &mut outcome, out, length, class) }
}

/// The classes of what is asked or changed of a file.
const BASIC: u32 = 4;
const RENAME: u32 = 10;
const LINK: u32 = 11;
const NETWORK_OPEN: u32 = 34;
const RENAME_WITH_FLAGS: u32 = 65;
const LINK_WITH_FLAGS: u32 = 72;

/// Gives an open file another name.
unsafe fn rename(
    file: HANDLE,
    outcome: *mut Outcome,
    asked: *const Rename,
    length: u32,
    class: u32,
) -> Status {
    let head = std::mem::offset_of!(Rename, name);
    // SAFETY: the caller's structure, read only as far as it says it is long.
    unsafe {
        let as_asked = || NtSetInformationFile::real(file, outcome, asked.cast(), length, class);
        let Some(told) = told() else {
            return as_asked();
        };
        if (length as usize) < head || (length as usize) < head + (*asked).length as usize {
            return as_asked();
        }
        let letters = std::slice::from_raw_parts(
            asked.cast::<u8>().add(head).cast::<u16>(),
            (*asked).length as usize / 2,
        );
        let Some(from) = path_of(told, file).map(|path| told.seen(&path)) else {
            return as_asked();
        };
        let text = Text {
            length: letters.len() as u16 * 2,
            room: letters.len() as u16 * 2,
            letters: letters.as_ptr().cast_mut(),
        };
        // A name alone is one in the same folder.
        let to = if (*asked).root.is_null() && !letters.contains(&u16::from(b'\\')) {
            let Ok(name) = String::from_utf16(letters) else {
                return as_asked();
            };
            join(
                from.rsplit_once('\\').map_or("", |(folder, _)| folder),
                &name,
            )
        } else {
            let object = Object {
                length: size_of::<Object>() as u32,
                root: (*asked).root,
                name: &text,
                attributes: nt::ANY_CASE,
                security: std::ptr::null(),
                quality: std::ptr::null(),
            };
            match named(told, &object) {
                Some(named) => named.path,
                None => return as_asked(),
            }
        };
        let own = match (told.file(&from, NARROW), told.file(&to, NARROW)) {
            (Place::Offered, Place::Offered) => {
                let flags = if matches!(class, RENAME | LINK) {
                    (*asked).flags & 1
                } else {
                    (*asked).flags
                };
                let link = matches!(class, LINK | LINK_WITH_FLAGS);
                return offered::rename(told, file, outcome, &to, flags, link);
            }
            // The rules on a file go with it to its new name, and the app's must not stay on a
            // file of the user's. Told that this is another disk, programs copy the file.
            (Place::Offered, _) | (_, Place::Offered) => return nt::NOT_SAME_DEVICE,
            (_, Place::Host) => return as_asked(),
            (_, Place::Own(own)) => own,
            (_, Place::System(own)) => {
                make_folders(&told.files, &own);
                own
            }
        };
        let name: Vec<u16> = format!(r"\??\{own}").encode_utf16().collect();
        let size = (head + name.len() * 2).max(size_of::<Rename>());
        let mut room = vec![0u64; size.div_ceil(8)];
        let changed = room.as_mut_ptr().cast::<Rename>();
        (*changed).flags = (*asked).flags;
        (*changed).length = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            changed.cast::<u8>().add(head).cast::<u16>(),
            name.len(),
        );
        NtSetInformationFile::real(file, outcome, changed.cast(), size as u32, class)
    }
}

pub static HOOKS: [&Hook; 9] = [
    &NtCreateFile::HOOK,
    &NtOpenFile::HOOK,
    &NtQueryAttributesFile::HOOK,
    &NtQueryFullAttributesFile::HOOK,
    &NtQueryInformationByName::HOOK,
    &NtDeleteFile::HOOK,
    &NtSetInformationFile::HOOK,
    &NtQueryInformationFile::HOOK,
    &NtQueryObject::HOOK,
];

in_front! {
    fn NtCreateFile(
        handle: *mut HANDLE,
        access: u32,
        asked: *const Object,
        outcome: *mut Outcome,
        size: *const i64,
        attributes: u32,
        share: u32,
        disposition: u32,
        options: u32,
        extended: *const c_void,
        extended_length: u32,
    ) -> Status {
        let request = Request {
            handle,
            access,
            asked,
            outcome,
            size,
            attributes,
            share,
            disposition,
            options,
            extended,
            extended_length,
        };
        // SAFETY: the caller's own arguments.
        unsafe { open(&request) }
    }

    fn NtOpenFile(
        handle: *mut HANDLE,
        access: u32,
        asked: *const Object,
        outcome: *mut Outcome,
        share: u32,
        options: u32,
    ) -> Status {
        let request = Request {
            access,
            share,
            options,
            ..Request::look(handle, asked, outcome)
        };
        // SAFETY: the caller's own arguments.
        unsafe { open(&request) }
    }

    fn NtQueryAttributesFile(asked: *const Object, out: *mut Basic) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe {
            look(
                asked,
                |object| real(object, out),
                |file| of_open(file, out.cast(), size_of::<Basic>() as u32, BASIC),
            )
        }
    }

    fn NtQueryFullAttributesFile(asked: *const Object, out: *mut [u64; 7]) -> Status {
        // SAFETY: the caller's own arguments; the structure is 56 bytes long.
        unsafe {
            look(
                asked,
                |object| real(object, out),
                |file| of_open(file, out.cast(), 56, NETWORK_OPEN),
            )
        }
    }

    fn NtQueryInformationByName(
        asked: *const Object,
        outcome: *mut Outcome,
        out: *mut c_void,
        length: u32,
        class: u32,
    ) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe {
            look(
                asked,
                |object| real(object, outcome, out, length, class),
                |file| NtQueryInformationFile::real(file, outcome, out, length, class),
            )
        }
    }

    fn NtDeleteFile(asked: *const Object) -> Status {
        // SAFETY: the caller's own argument.
        unsafe {
            let own = told().and_then(|told| match told.file(&named(told, asked)?.path, NARROW) {
                Place::Own(own) | Place::System(own) => Name::file(&own, asked),
                Place::Host | Place::Offered => None,
            });
            match own {
                Some(name) => real(name.object()),
                None => real(asked),
            }
        }
    }

    fn NtSetInformationFile(
        file: HANDLE,
        outcome: *mut Outcome,
        asked: *const c_void,
        length: u32,
        class: u32,
    ) -> Status {
        // SAFETY: the caller's own arguments.
        unsafe {
            match class {
                RENAME | LINK | RENAME_WITH_FLAGS | LINK_WITH_FLAGS => {
                    rename(file, outcome, asked.cast(), length, class)
                }
                _ => real(file, outcome, asked, length, class),
            }
        }
    }
}

as_they_are! {
    fn NtQueryInformationFile(
        file: HANDLE,
        outcome: *mut Outcome,
        out: *mut c_void,
        length: u32,
        class: u32,
    ) -> Status;
    fn NtQueryObject(
        object: HANDLE,
        class: u32,
        out: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> Status;
}
