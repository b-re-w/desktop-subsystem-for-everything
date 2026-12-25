//! The names of the app's windows. The same app may be installed on the host, so a window of the
//! sandbox says in its title which of the two it is, and the taskbar and the list of windows
//! with it.

use std::ffi::c_void;

use dsw_view::shown::window_id;
use dsx_base::sandbox::app_name;
use windows_sys::core::{s, w, BOOL, PCSTR, PCWSTR};
use windows_sys::Win32::Foundation::{FARPROC, HANDLE, HWND};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_STYLE, WS_CAPTION, WS_CHILD};

use crate::hook::{in_front, Hook};
use crate::programs::{text, wide};
use crate::told;

/// The title of an app's window, or `None` when it stays as it is.
fn named(title: &str) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let named = app_name(title, true);
    (named != title).then_some(named)
}

/// Whether a window of this style has a title the user sees: one of its own on the desktop.
fn has_title(style: u32) -> bool {
    style & WS_CAPTION == WS_CAPTION && style & WS_CHILD == 0
}

/// The style of an open window. This library is not linked with the one that knows windows, since
/// programs without windows do not load that.
unsafe fn style_of(window: HWND) -> u32 {
    type Style = unsafe extern "system" fn(HWND, i32) -> i32;
    // SAFETY: the function has this type, and its library is loaded: a window is asked about.
    unsafe {
        let library = GetModuleHandleW(w!("user32.dll"));
        let found: FARPROC = GetProcAddress(library, s!("GetWindowLongW"));
        match found {
            Some(found) => {
                let style: Style = std::mem::transmute(found);
                style(window, GWL_STYLE) as u32
            }
            None => 0,
        }
    }
}

/// `title`, in the user's code page, with what says where the app is from. That is plain ASCII, so it
/// goes after the bytes as they are.
unsafe fn named_bytes(title: PCSTR) -> Option<Vec<u8>> {
    if title.is_null() {
        return None;
    }
    // SAFETY: the title ends with a zero.
    let bytes = unsafe { std::ffi::CStr::from_ptr(title.cast()) }.to_bytes();
    let suffix = app_name("", true);
    if bytes.is_empty() || bytes.ends_with(suffix.as_bytes()) {
        return None;
    }
    Some([bytes, suffix.as_bytes(), &[0]].concat())
}

pub static SHELL: [&Hook; 1] = [&SetCurrentProcessExplicitAppUserModelID::HOOK];

pub static WINDOWS: [&Hook; 4] = [
    &CreateWindowExW::HOOK,
    &CreateWindowExA::HOOK,
    &SetWindowTextW::HOOK,
    &SetWindowTextA::HOOK,
];

in_front! {
    /// What the taskbar is to know this program's windows by. The same app on the host says the
    /// same of its own.
    fn SetCurrentProcessExplicitAppUserModelID(id: PCWSTR) -> i32 {
        // SAFETY: the caller's own argument, and a text that outlives the call.
        unsafe {
            let own = told()
                .and_then(|told| Some(wide(&window_id(&told.app, &text(id)?))));
            real(own.as_ref().map_or(id, |own| own.as_ptr()))
        }
    }

    fn CreateWindowExW(
        more: u32,
        class: PCWSTR,
        title: PCWSTR,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HANDLE,
        module: HANDLE,
        given: *const c_void,
    ) -> HWND {
        // SAFETY: the caller's own arguments, and a title that outlives the call.
        unsafe {
            let changed = has_title(style)
                .then(|| named(&text(title)?))
                .flatten()
                .map(|title| wide(&title));
            let title = changed.as_ref().map_or(title, |title| title.as_ptr());
            real(more, class, title, style, x, y, width, height, parent, menu, module, given)
        }
    }

    fn CreateWindowExA(
        more: u32,
        class: PCSTR,
        title: PCSTR,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HANDLE,
        module: HANDLE,
        given: *const c_void,
    ) -> HWND {
        // SAFETY: the caller's own arguments, and a title that outlives the call.
        unsafe {
            let changed = has_title(style).then(|| named_bytes(title)).flatten();
            let title = changed.as_ref().map_or(title, |title| title.as_ptr());
            real(more, class, title, style, x, y, width, height, parent, menu, module, given)
        }
    }

    fn SetWindowTextW(window: HWND, title: PCWSTR) -> BOOL {
        // SAFETY: the caller's own arguments, and a title that outlives the call.
        unsafe {
            let changed = text(title)
                .filter(|_| has_title(style_of(window)))
                .and_then(|title| named(&title))
                .map(|title| wide(&title));
            real(window, changed.as_ref().map_or(title, |title| title.as_ptr()))
        }
    }

    fn SetWindowTextA(window: HWND, title: PCSTR) -> BOOL {
        // SAFETY: the caller's own arguments, and a title that outlives the call.
        unsafe {
            let changed = has_title(style_of(window))
                .then(|| named_bytes(title))
                .flatten();
            real(window, changed.as_ref().map_or(title, |title| title.as_ptr()))
        }
    }
}
