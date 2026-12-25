//! The part of Detours the sandbox uses, as its header declares it.
//!
//! A program inside the sandbox gets one library of ours: Detours writes it into the import table
//! of the program's image in memory, before the program runs, and no file is changed. The library
//! then puts itself in front of the functions that name files and keys.
#![cfg(windows)]

use std::ffi::{c_char, c_void};
use std::ptr::null;

use windows_sys::core::{BOOL, GUID, PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_GEN_FAILURE, HANDLE, HMODULE,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_UNKNOWN;
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, IsWow64Process2, WaitForSingleObject, INFINITE, PROCESS_INFORMATION,
    STARTUPINFOW,
};

/// `CreateProcessW`, or the way to it when something is in front of it.
pub type CreateProcess = unsafe extern "system" fn(
    PCWSTR,
    PWSTR,
    *const SECURITY_ATTRIBUTES,
    *const SECURITY_ATTRIBUTES,
    BOOL,
    u32,
    *const c_void,
    PCWSTR,
    *const STARTUPINFOW,
    *mut PROCESS_INFORMATION,
) -> BOOL;

/// What `DetourEnumerateExports` calls for each function: context, ordinal, name and code.
pub type EachExport =
    unsafe extern "system" fn(*mut c_void, u32, *const c_char, *mut c_void) -> BOOL;

extern "system" {
    pub fn DetourTransactionBegin() -> i32;
    pub fn DetourTransactionAbort() -> i32;
    pub fn DetourTransactionCommit() -> i32;
    pub fn DetourUpdateThread(thread: HANDLE) -> i32;
    /// `place` holds the function to be in front of, and from the commit on the way to it.
    pub fn DetourAttach(place: *mut *mut c_void, ours: *mut c_void) -> i32;
    pub fn DetourEnumerateExports(
        module: HMODULE,
        context: *mut c_void,
        each: Option<EachExport>,
    ) -> BOOL;
    pub fn DetourRestoreAfterWith() -> BOOL;
    pub fn DetourFindPayloadEx(name: *const GUID, size: *mut u32) -> *mut c_void;
    pub fn DetourCopyPayloadToProcess(
        process: HANDLE,
        name: *const GUID,
        data: *const c_void,
        size: u32,
    ) -> BOOL;
    /// Ours, in `put_in.cpp`: gives a suspended process the library that fits it.
    fn PutLibraryIn(process: HANDLE, library: *const c_char) -> BOOL;
}

/// The name of what a program inside is told, among what Detours can leave in a process.
pub const TOLD: GUID = GUID::from_u128(0x3f0d6b1a_52c7_4be9_9a56_0d5c1d7e8b42);

/// Gives the suspended process `process`, of this program's own word size, the library that fits it
/// of those beside `library`, which is the one for programs of this computer's processor and whose
/// name ends in `64.dll` (`put_in.cpp`).
///
/// # Safety
///
/// `process` is the open handle of a process that was started suspended, and `library` ends with a
/// zero.
pub unsafe fn put_library_in(process: HANDLE, library: &[u8]) -> bool {
    // SAFETY: the caller's promise.
    unsafe { PutLibraryIn(process, library.as_ptr().cast()) != 0 }
}

/// Gives the suspended process `made` the library that fits it, as [`put_library_in`] does for one
/// of this program's word size, and `told`, before it runs anything. One of the other word size is
/// changed by the helper of that size beside the library, which `create` starts. The host's last
/// error says why when it fails.
///
/// # Safety
///
/// `made` holds the open handles of a process that was started suspended, and `library` ends
/// with a zero.
pub unsafe fn put_in(
    made: &PROCESS_INFORMATION,
    library: &[u8],
    told: &[u8],
    create: CreateProcess,
) -> bool {
    // SAFETY: the caller keeps the handles open, and all pointers outlive the calls.
    unsafe {
        SetLastError(0);
        let done = match is_of_other_size(made.hProcess) {
            Some(true) => have_it_put_in(made.dwProcessId, library, create),
            Some(false) => put_library_in(made.hProcess, library),
            None => false,
        } && DetourCopyPayloadToProcess(
            made.hProcess,
            &TOLD,
            told.as_ptr().cast(),
            told.len() as u32,
        ) != 0;
        if !done && GetLastError() == 0 {
            SetLastError(ERROR_GEN_FAILURE);
        }
        done
    }
}

/// Whether the words of `process` are not as long as this program's; `None` when the host does not
/// say. It is one of 64 bits.
unsafe fn is_of_other_size(process: HANDLE) -> Option<bool> {
    let (mut guest, mut host) = (0, 0);
    // SAFETY: the caller's handle is open.
    let said = unsafe { IsWow64Process2(process, &mut guest, &mut host) } != 0;
    // One of the host's own size runs as no guest.
    let is_narrow = guest != IMAGE_FILE_MACHINE_UNKNOWN;
    said.then_some(is_narrow != cfg!(target_pointer_width = "32"))
}

/// Has a program of the other word size give `process` its library, and waits until it did.
unsafe fn have_it_put_in(process: u32, library: &[u8], create: CreateProcess) -> bool {
    let library = String::from_utf8_lossy(library.strip_suffix(&[0]).unwrap_or(library));
    let folder = library.rfind('\\').map_or("", |end| &library[..=end]);
    let size = if cfg!(target_pointer_width = "32") {
        64
    } else {
        32
    };
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let program = format!("{folder}dsw-helper{size}.exe");
    let mut line = wide(&format!("\"{program}\" {process} \"{library}\""));
    let program = wide(&program);
    // SAFETY: both structures are numbers and pointers that may be null, and all outlive the calls.
    unsafe {
        let mut start: STARTUPINFOW = std::mem::zeroed();
        start.cb = size_of::<STARTUPINFOW>() as u32;
        let mut helper: PROCESS_INFORMATION = std::mem::zeroed();
        if create(
            program.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            0,
            null(),
            null(),
            &start,
            &mut helper,
        ) == 0
        {
            return false;
        }
        let mut code = ERROR_GEN_FAILURE;
        WaitForSingleObject(helper.hProcess, INFINITE);
        GetExitCodeProcess(helper.hProcess, &mut code);
        CloseHandle(helper.hThread);
        CloseHandle(helper.hProcess);
        SetLastError(code);
        code == 0
    }
}
