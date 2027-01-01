//! Windows commits memory before it is used, and refuses once the paging file cannot hold more.

use super::Physical;
use std::ptr::null;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_COMMITMENT_LIMIT, ERROR_NOT_ENOUGH_MEMORY, ERROR_NOT_ENOUGH_QUOTA,
    ERROR_NO_SYSTEM_RESOURCES, ERROR_OUTOFMEMORY, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Memory::{
    CreateMemoryResourceNotification, HighMemoryResourceNotification, VirtualAlloc, VirtualFree,
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

pub(super) fn has_room(len: u64) -> bool {
    // SAFETY: a new range anywhere the system chooses, which is given back whole at once and
    // never touched.
    unsafe {
        let there = VirtualAlloc(
            null(),
            len.max(1) as usize,
            MEM_RESERVE | MEM_COMMIT,
            PAGE_READWRITE,
        );
        !there.is_null() && VirtualFree(there, 0, MEM_RELEASE) != 0
    }
}

/// Windows sets an object while its memory is plenty, and another while it is low. Between the two it is
/// short: what is refused then has the first to wait for.
pub(super) fn physical_comes(at_most: std::time::Duration) -> Physical {
    // SAFETY: a plain value; the handle is this function's own and is closed once here.
    unsafe {
        let plenty = CreateMemoryResourceNotification(HighMemoryResourceNotification);
        if plenty.is_null() {
            return Physical::Not;
        }
        let waits = |for_ms: u32| WaitForSingleObject(plenty, for_ms) == WAIT_OBJECT_0;
        let found = if waits(0) {
            Physical::There
        } else if waits(at_most.as_millis().try_into().unwrap_or(u32::MAX - 1)) {
            Physical::Came
        } else {
            Physical::Not
        };
        CloseHandle(plenty);
        found
    }
}

pub(super) fn is_refusal(why: &std::io::Error) -> bool {
    why.raw_os_error().is_some_and(|code| {
        matches!(
            code as u32,
            ERROR_COMMITMENT_LIMIT
                | ERROR_NOT_ENOUGH_MEMORY
                | ERROR_NOT_ENOUGH_QUOTA
                | ERROR_NO_SYSTEM_RESOURCES
                | ERROR_OUTOFMEMORY
        )
    })
}
