//! The part of Detours the sandbox uses, as its header declares it.
//!
//! A program inside the sandbox gets one library of ours: Detours writes it into the import table
//! of the program's image in memory, before the program runs, and no file is changed. The library
//! then puts itself in front of the functions that name files and keys.
#![cfg(windows)]

use std::ffi::{c_char, c_void};

use windows_sys::core::{BOOL, GUID, PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{HANDLE, HMODULE};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Threading::{PROCESS_INFORMATION, STARTUPINFOW};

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
    pub fn DetourIsHelperProcess() -> BOOL;
    pub fn DetourRestoreAfterWith() -> BOOL;
    pub fn DetourFinishHelperProcess(window: HANDLE, module: HMODULE, line: *mut c_char, show: i32);
    pub fn DetourFindPayloadEx(name: *const GUID, size: *mut u32) -> *mut c_void;
    pub fn DetourCopyPayloadToProcess(
        process: HANDLE,
        name: *const GUID,
        data: *const c_void,
        size: u32,
    ) -> BOOL;
    pub fn DetourUpdateProcessWithDll(
        process: HANDLE,
        libraries: *const *const c_char,
        count: u32,
    ) -> BOOL;
    pub fn DetourProcessViaHelperW(
        process: u32,
        library: *const c_char,
        create: Option<CreateProcess>,
    ) -> BOOL;
}

/// The name of what a program inside is told, among what Detours can leave in a process.
pub const TOLD: GUID = GUID::from_u128(0x3f0d6b1a_52c7_4be9_9a56_0d5c1d7e8b42);

/// Gives the suspended process `made` the library `library` and `told` before it runs anything.
/// A program for the other word size is changed by a helper of that size, which `create` starts;
/// the library's name ends in `64.dll` or `32.dll`, and Detours takes the one that fits.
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
    let name = library.as_ptr().cast::<c_char>();
    // SAFETY: the caller keeps the handles open, and all pointers outlive the calls.
    unsafe {
        (DetourUpdateProcessWithDll(made.hProcess, &name, 1) != 0
            || DetourProcessViaHelperW(made.dwProcessId, name, Some(create)) != 0)
            && DetourCopyPayloadToProcess(
                made.hProcess,
                &TOLD,
                told.as_ptr().cast(),
                told.len() as u32,
            ) != 0
    }
}
