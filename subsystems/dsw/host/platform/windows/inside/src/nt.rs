//! The kernel's structures and numbers that are needed here, as Microsoft documents them for
//! drivers and in `winternl.h`.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::HANDLE;

pub type Status = i32;

pub const SUCCESS: Status = 0;
pub const BUFFER_OVERFLOW: Status = 0x8000_0005_u32 as i32;
pub const NO_MORE_FILES: Status = 0x8000_0006_u32 as i32;
pub const NO_MORE_ENTRIES: Status = 0x8000_001A_u32 as i32;
pub const NO_SUCH_FILE: Status = 0xC000_000F_u32 as i32;
pub const ACCESS_DENIED: Status = 0xC000_0022_u32 as i32;
pub const BUFFER_TOO_SMALL: Status = 0xC000_0023_u32 as i32;
pub const NAME_NOT_FOUND: Status = 0xC000_0034_u32 as i32;
pub const NAME_COLLISION: Status = 0xC000_0035_u32 as i32;
pub const SHARING_VIOLATION: Status = 0xC000_0043_u32 as i32;
pub const MAPPED_BY_A_PROGRAM: Status = 0xC000_0243_u32 as i32;
pub const PATH_NOT_FOUND: Status = 0xC000_003A_u32 as i32;
pub const PRIVILEGE_NOT_HELD: Status = 0xC000_0061_u32 as i32;
pub const NOT_SAME_DEVICE: Status = 0xC000_00D4_u32 as i32;
pub const NAME_TOO_LONG: Status = 0xC000_0106_u32 as i32;

/// Whether a call did what it was asked to.
pub fn done(status: Status) -> bool {
    status >= 0
}

pub fn is_missing(status: Status) -> bool {
    matches!(status, NAME_NOT_FOUND | PATH_NOT_FOUND | NO_SUCH_FILE)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    /// In bytes, as is the room.
    pub length: u16,
    pub room: u16,
    pub letters: *mut u16,
}

impl Text {
    /// # Safety
    ///
    /// The letters are as many as the length says.
    pub unsafe fn read(&self) -> Option<String> {
        if self.letters.is_null() || self.length == 0 {
            return Some(String::new());
        }
        // SAFETY: the caller's promise.
        let letters =
            unsafe { std::slice::from_raw_parts(self.letters, usize::from(self.length) / 2) };
        String::from_utf16(letters).ok()
    }
}

/// `OBJECT_ATTRIBUTES`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Object {
    pub length: u32,
    pub root: HANDLE,
    pub name: *const Text,
    pub attributes: u32,
    pub security: *const c_void,
    pub quality: *const c_void,
}

/// Names are compared without regard to case (`OBJ_CASE_INSENSITIVE`).
pub const ANY_CASE: u32 = 0x40;

/// A name of ours for the kernel, with everything its structures point to.
pub struct Name {
    object: Object,
    text: Text,
    _letters: Vec<u16>,
}

impl Name {
    /// `path` in place of what `asked` names. Nothing of the security the caller asked for goes
    /// along: the new thing has the rules of the folder or key it is made in, which are the
    /// app's own, and an installer's rules for administrators would shut the app itself out.
    ///
    /// # Safety
    ///
    /// `asked` is null or the caller's structure.
    pub unsafe fn new(path: &str, asked: *const Object) -> Option<Box<Name>> {
        let mut letters: Vec<u16> = path.encode_utf16().collect();
        let length = u16::try_from(letters.len() * 2).ok()?;
        let (attributes, quality) = if asked.is_null() {
            (ANY_CASE, std::ptr::null())
        } else {
            // SAFETY: the caller's promise.
            unsafe { ((*asked).attributes, (*asked).quality) }
        };
        let mut name = Box::new(Name {
            object: Object {
                length: size_of::<Object>() as u32,
                root: std::ptr::null_mut(),
                name: std::ptr::null(),
                attributes,
                security: std::ptr::null(),
                quality,
            },
            text: Text {
                length,
                room: length,
                letters: letters.as_mut_ptr(),
            },
            _letters: letters,
        });
        name.object.name = &name.text;
        Some(name)
    }

    /// The file at `path`, a path with its drive.
    ///
    /// # Safety
    ///
    /// As for [`Name::new`].
    pub unsafe fn file(path: &str, asked: *const Object) -> Option<Box<Name>> {
        // SAFETY: the caller's promise.
        unsafe { Name::new(&format!(r"\??\{path}"), asked) }
    }

    pub fn object(&self) -> *const Object {
        &self.object
    }
}

/// `IO_STATUS_BLOCK`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Outcome {
    /// A status in the place of a pointer.
    pub status: *mut c_void,
    pub information: usize,
}

impl Outcome {
    pub const NONE: Outcome = Outcome {
        status: std::ptr::null_mut(),
        information: 0,
    };
}

/// `FILE_BASIC_INFORMATION`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Basic {
    pub times: [i64; 4],
    pub attributes: u32,
}

/// `FILE_RENAME_INFORMATION` and `FILE_LINK_INFORMATION`: the flags are one byte in the old form.
#[repr(C)]
pub struct Rename {
    pub flags: u32,
    pub root: HANDLE,
    pub length: u32,
    pub name: [u16; 1],
}
