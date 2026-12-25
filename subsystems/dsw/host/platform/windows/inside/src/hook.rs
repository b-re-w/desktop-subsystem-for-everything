//! Being in front of a function of the host, and the way on to it.
//!
//! The kernel's calls and the starts of programs are taken as the library is loaded, when the
//! process has one thread. Functions of libraries that a program may or may not load are taken
//! when it loads them: the loader says so before the library runs anything.

use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::AtomicPtr;

use dsw_detours::{
    DetourAttach, DetourEnumerateExports, DetourTransactionAbort, DetourTransactionBegin,
    DetourTransactionCommit,
};
use windows_sys::core::{s, w, BOOL, PCSTR};
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

use crate::nt::Text;
use dsw_view::paths::same;

/// Declares functions of ours that are in front of the host's. Each becomes a module of the
/// function's name, with `real`, the way on to the host's, and `HOOK`, what [`start`] needs.
macro_rules! in_front {
    ($($(#[$note:meta])* fn $name:ident($($arg:ident: $kind:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        pub mod $name {
            #[allow(unused_imports)]
            use super::*;
            use std::sync::atomic::{AtomicPtr, Ordering};

            static PLACE: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
            type Function = unsafe extern "system" fn($($kind),*) $(-> $ret)?;

            pub static HOOK: $crate::hook::Hook = $crate::hook::Hook {
                name: stringify!($name),
                place: &PLACE,
                ours: ours as Function as *const std::ffi::c_void,
            };

            /// The host's own function.
            ///
            /// # Safety
            ///
            /// As the host's function asks, once the hook is in place.
            #[allow(clippy::too_many_arguments, dead_code)]
            pub unsafe extern "system" fn real($($arg: $kind),*) $(-> $ret)? {
                // SAFETY: the place holds a function of this type since the library was loaded.
                unsafe {
                    let real: Function = std::mem::transmute(PLACE.load(Ordering::Relaxed));
                    real($($arg),*)
                }
            }

            $(#[$note])*
            #[allow(clippy::too_many_arguments)]
            unsafe extern "system" fn ours($($arg: $kind),*) $(-> $ret)? $body
        }
    )*};
}
pub(crate) use in_front;

/// Declares functions of the host that are called and left as they are.
macro_rules! as_they_are {
    ($(fn $name:ident($($arg:ident: $kind:ty),* $(,)?) -> $ret:ty;)*) => {$(
        pub mod $name {
            #[allow(unused_imports)]
            use super::*;
            use std::sync::atomic::{AtomicPtr, Ordering};

            static PLACE: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

            pub static HOOK: $crate::hook::Hook = $crate::hook::Hook {
                name: stringify!($name),
                place: &PLACE,
                ours: std::ptr::null(),
            };

            /// The host's own function.
            ///
            /// # Safety
            ///
            /// As the host's function asks, once the library was loaded.
            pub unsafe fn real($($arg: $kind),*) -> $ret {
                type Function = unsafe extern "system" fn($($kind),*) -> $ret;
                // SAFETY: the place holds a function of this type since the library was loaded.
                unsafe {
                    let real: Function = std::mem::transmute(PLACE.load(Ordering::Relaxed));
                    real($($arg),*)
                }
            }
        }
    )*};
}
pub(crate) use as_they_are;

/// A function of ours that is in front of the host's.
pub struct Hook {
    pub name: &'static str,
    /// Where the way on to the host's function is.
    pub place: &'static AtomicPtr<c_void>,
    /// Null for a function that is only called.
    pub ours: *const c_void,
}

// SAFETY: a function's address, which is the same for every thread.
unsafe impl Sync for Hook {}

pub type Hooks = &'static [&'static Hook];

/// The functions taken of a library when the program loads it.
static LATER: [(&str, Hooks); 7] = [
    ("msi.dll", &crate::programs::INSTALLER),
    ("sechost.dll", &crate::refused::SERVICES),
    ("setupapi.dll", &crate::refused::DEVICES),
    ("newdev.dll", &crate::refused::NEW_DEVICES),
    ("shell32.dll", &crate::programs::SHELL),
    ("shell32.dll", &crate::titles::SHELL),
    ("user32.dll", &crate::titles::WINDOWS),
];

/// Takes the functions of the libraries every program has, and waits for the others. `false` when
/// one cannot be taken: the program would then see files and keys that are not its own.
///
/// # Safety
///
/// Called once, while the process has one thread.
pub unsafe fn start() -> bool {
    // SAFETY: the two libraries are in every process, and all pointers outlive the calls.
    unsafe {
        let kernel = GetModuleHandleW(w!("ntdll.dll"));
        let base = GetModuleHandleW(w!("kernelbase.dll"));
        if kernel.is_null() || base.is_null() {
            return false;
        }
        let ours: [(HMODULE, Hooks); 7] = [
            (kernel, &crate::files::HOOKS),
            (kernel, &crate::folders::HOOKS),
            (kernel, &crate::keys::HOOKS),
            (kernel, &crate::refused::KERNEL),
            (base, &crate::programs::HOOKS),
            (base, &crate::rights::HOOKS),
            (base, &crate::volumes::HOOKS),
        ];
        let mut found = Vec::new();
        for (library, hooks) in ours {
            for hook in hooks {
                match address(library, hook.name) {
                    Some(real) => found.push((*hook, real)),
                    // Functions that newer hosts added: a program of an older one has none
                    // to call.
                    None if NEWER.contains(&hook.name) => {}
                    None => return false,
                }
            }
        }
        if !take(&found) {
            return false;
        }
        for (library, hooks) in &LATER {
            let name: Vec<u16> = library.encode_utf16().chain([0]).collect();
            let module = GetModuleHandleW(name.as_ptr());
            if !module.is_null() {
                take_exports(module, hooks);
            }
        }
        hear_of_libraries(kernel)
    }
}

/// Functions not every host has.
const NEWER: &[&str] = &["NtQueryDirectoryFileEx", "NtQueryInformationByName"];

/// # Safety
///
/// `library` is loaded.
unsafe fn address(library: HMODULE, name: &str) -> Option<*mut c_void> {
    let name: Vec<u8> = name.bytes().chain([0]).collect();
    // SAFETY: the name ends with a zero.
    let found = unsafe { GetProcAddress(library, name.as_ptr() as PCSTR) }?;
    Some(found as *mut c_void)
}

/// # Safety
///
/// Each address is of a function of its hook's type, and no other thread runs one now.
unsafe fn take(found: &[(&Hook, *mut c_void)]) -> bool {
    // SAFETY: the places live as long as the process.
    unsafe {
        if DetourTransactionBegin() != 0 {
            return false;
        }
        for (hook, real) in found {
            hook.place
                .store(*real, std::sync::atomic::Ordering::Relaxed);
            if !hook.ours.is_null() && DetourAttach(hook.place.as_ptr(), hook.ours.cast_mut()) != 0
            {
                DetourTransactionAbort();
                return false;
            }
        }
        DetourTransactionCommit() == 0
    }
}

/// Takes `hooks` of a library that has not run yet. The loader is not asked for the functions: it
/// would start the library.
///
/// # Safety
///
/// `library` is mapped.
unsafe fn take_exports(library: HMODULE, hooks: Hooks) {
    struct Looking {
        hooks: Hooks,
        found: Vec<(&'static Hook, *mut c_void)>,
    }
    unsafe extern "system" fn each(
        context: *mut c_void,
        _: u32,
        name: *const c_char,
        code: *mut c_void,
    ) -> BOOL {
        if name.is_null() || code.is_null() {
            return 1;
        }
        // SAFETY: the context is the structure below, and the name ends with a zero.
        let (looking, name) = unsafe { (&mut *context.cast::<Looking>(), CStr::from_ptr(name)) };
        for hook in looking.hooks {
            if name.to_bytes() == hook.name.as_bytes() {
                looking.found.push((*hook, code));
            }
        }
        1
    }
    let mut looking = Looking {
        hooks,
        found: Vec::new(),
    };
    // SAFETY: the context outlives the call. What is found is of the hooks' types by its name. A
    // function that is not there or cannot be taken does without: none of these lets a program
    // out of its own files and keys.
    unsafe {
        DetourEnumerateExports(library, (&raw mut looking).cast(), Some(each));
        take(&looking.found);
    }
}

/// What the loader says of a library (`LDR_DLL_LOADED_NOTIFICATION_DATA`).
#[repr(C)]
struct Loaded {
    flags: u32,
    path: *const Text,
    name: *const Text,
    base: *mut c_void,
    size: u32,
}

/// The library was loaded, rather than unloaded.
const LOADED: u32 = 1;

unsafe extern "system" fn told_of_library(reason: u32, library: *const Loaded, _: *mut c_void) {
    if reason != LOADED {
        return;
    }
    // SAFETY: the loader's structure, for the time of the call.
    unsafe {
        let Some(name) = (*(*library).name).read() else {
            return;
        };
        for (later, hooks) in &LATER {
            if same(&name, later) {
                take_exports((*library).base.cast(), hooks);
            }
        }
    }
}

/// # Safety
///
/// `kernel` is `ntdll.dll`.
unsafe fn hear_of_libraries(kernel: HMODULE) -> bool {
    type Hear =
        unsafe extern "system" fn(u32, *const c_void, *const c_void, *mut *mut c_void) -> i32;
    // SAFETY: the function has this type, and what it is given lives as long as the process.
    unsafe {
        let Some(hear) = GetProcAddress(kernel, s!("LdrRegisterDllNotification")) else {
            return false;
        };
        let hear: Hear = std::mem::transmute(hear);
        let mut kept = std::ptr::null_mut();
        let told: unsafe extern "system" fn(u32, *const Loaded, *mut c_void) = told_of_library;
        hear(0, told as *const c_void, std::ptr::null(), &mut kept) >= 0
    }
}
