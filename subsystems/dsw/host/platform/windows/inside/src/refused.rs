//! What no app of the sandbox can do, told to the host's program: installing a driver, which runs
//! in the host's kernel, and installing a service, which the host runs outside of every container.
//! The host refuses both itself. This library only sees what was tried, so that the user can be
//! told why the app does not work here.

use std::ffi::c_void;

use windows_sys::core::{BOOL, PCSTR, PCWSTR};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED};

use crate::hook::{in_front, Hook};
use crate::keys::note;
use crate::nt::{self, Status, Text};
use crate::programs::text;
use crate::told;

#[derive(Clone, Copy)]
pub enum Refused {
    Driver,
    Service,
}

/// Tells the host's program that `name` was refused.
pub fn refuse(what: Refused, name: &str) {
    let Some(told) = told() else {
        return;
    };
    let value = match what {
        Refused::Driver => "driver",
        Refused::Service => "service",
    };
    note(told, value, name);
}

/// A service that is a driver: of the kernel, of a file system, or one that knows file systems.
const DRIVERS: u32 = 0x1 | 0x2 | 0x8;
/// To reach the list of services and nothing more, which every container may.
const CONNECT: u32 = 0x1;

type Manager = *mut c_void;

fn saw_service(kind: u32, name: &str) {
    let what = if kind & DRIVERS != 0 {
        Refused::Driver
    } else {
        Refused::Service
    };
    refuse(what, name);
}

unsafe fn narrow_text(letters: PCSTR) -> String {
    if letters.is_null() {
        return String::new();
    }
    // SAFETY: the text ends with a zero.
    unsafe { std::ffi::CStr::from_ptr(letters.cast()) }
        .to_string_lossy()
        .into_owned()
}

pub static KERNEL: [&Hook; 1] = [&NtLoadDriver::HOOK];

pub static SERVICES: [&Hook; 4] = [
    &OpenSCManagerW::HOOK,
    &OpenSCManagerA::HOOK,
    &CreateServiceW::HOOK,
    &CreateServiceA::HOOK,
];

pub static DEVICES: [&Hook; 2] = [&SetupCopyOEMInfW::HOOK, &SetupCopyOEMInfA::HOOK];

pub static NEW_DEVICES: [&Hook; 4] = [
    &DiInstallDriverW::HOOK,
    &DiInstallDriverA::HOOK,
    &UpdateDriverForPlugAndPlayDevicesW::HOOK,
    &UpdateDriverForPlugAndPlayDevicesA::HOOK,
];

in_front! {
    fn NtLoadDriver(key: *const Text) -> Status {
        // SAFETY: the caller's own argument.
        let name = unsafe {
            if key.is_null() {
                None
            } else {
                (*key).read()
            }
        };
        refuse(Refused::Driver, &name.unwrap_or_default());
        nt::PRIVILEGE_NOT_HELD
    }

    /// The right to make a service is refused here, before the program says what kind it is of.
    /// It gets the list without that right, and is refused when it makes one.
    fn OpenSCManagerW(machine: PCWSTR, list: PCWSTR, access: u32) -> Manager {
        // SAFETY: the caller's own arguments.
        unsafe {
            let manager = real(machine, list, access);
            if manager.is_null() && GetLastError() == ERROR_ACCESS_DENIED {
                return real(machine, list, CONNECT);
            }
            manager
        }
    }

    /// See `OpenSCManagerW`.
    fn OpenSCManagerA(machine: PCSTR, list: PCSTR, access: u32) -> Manager {
        // SAFETY: the caller's own arguments.
        unsafe {
            let manager = real(machine, list, access);
            if manager.is_null() && GetLastError() == ERROR_ACCESS_DENIED {
                return real(machine, list, CONNECT);
            }
            manager
        }
    }

    fn CreateServiceW(
        manager: Manager,
        name: PCWSTR,
        shown: PCWSTR,
        access: u32,
        kind: u32,
        start: u32,
        error: u32,
        program: PCWSTR,
        group: PCWSTR,
        tag: *mut u32,
        needs: PCWSTR,
        user: PCWSTR,
        password: PCWSTR,
    ) -> Manager {
        // SAFETY: the caller's own arguments.
        unsafe {
            saw_service(kind, &text(name).unwrap_or_default());
            real(
                manager, name, shown, access, kind, start, error, program, group, tag, needs,
                user, password,
            )
        }
    }

    fn CreateServiceA(
        manager: Manager,
        name: PCSTR,
        shown: PCSTR,
        access: u32,
        kind: u32,
        start: u32,
        error: u32,
        program: PCSTR,
        group: PCSTR,
        tag: *mut u32,
        needs: PCSTR,
        user: PCSTR,
        password: PCSTR,
    ) -> Manager {
        // SAFETY: the caller's own arguments.
        unsafe {
            saw_service(kind, &narrow_text(name));
            real(
                manager, name, shown, access, kind, start, error, program, group, tag, needs,
                user, password,
            )
        }
    }

    fn SetupCopyOEMInfW(
        file: PCWSTR,
        place: PCWSTR,
        kind: u32,
        style: u32,
        out: *mut u16,
        length: u32,
        needed: *mut u32,
        name: *mut *mut u16,
    ) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            refuse(Refused::Driver, &text(file).unwrap_or_default());
            real(file, place, kind, style, out, length, needed, name)
        }
    }

    fn SetupCopyOEMInfA(
        file: PCSTR,
        place: PCSTR,
        kind: u32,
        style: u32,
        out: *mut u8,
        length: u32,
        needed: *mut u32,
        name: *mut *mut u8,
    ) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            refuse(Refused::Driver, &narrow_text(file));
            real(file, place, kind, style, out, length, needed, name)
        }
    }

    fn DiInstallDriverW(window: *mut c_void, file: PCWSTR, flags: u32, restart: *mut BOOL) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            refuse(Refused::Driver, &text(file).unwrap_or_default());
            real(window, file, flags, restart)
        }
    }

    fn DiInstallDriverA(window: *mut c_void, file: PCSTR, flags: u32, restart: *mut BOOL) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            refuse(Refused::Driver, &narrow_text(file));
            real(window, file, flags, restart)
        }
    }

    fn UpdateDriverForPlugAndPlayDevicesW(
        window: *mut c_void,
        device: PCWSTR,
        file: PCWSTR,
        flags: u32,
        restart: *mut BOOL,
    ) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            refuse(Refused::Driver, &text(file).unwrap_or_default());
            real(window, device, file, flags, restart)
        }
    }

    fn UpdateDriverForPlugAndPlayDevicesA(
        window: *mut c_void,
        device: PCSTR,
        file: PCSTR,
        flags: u32,
        restart: *mut BOOL,
    ) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            refuse(Refused::Driver, &narrow_text(file));
            real(window, device, file, flags, restart)
        }
    }
}
