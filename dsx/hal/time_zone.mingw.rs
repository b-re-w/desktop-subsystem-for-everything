//! Windows' time zone. Windows has names of its own ("Korea Standard Time"), and its ICU says which one of the IANA
//! database's stands for each in the country the user lives in.
//!
//! Windows broadcasts `WM_TIMECHANGE` to the windows at the top when the time zone is another, by which WSL's service
//! hears of it too (`LxssUserSession.cpp` of microsoft/WSL). A window that is for messages alone gets no broadcast, so
//! this one is a hidden window at the top, on a thread that waits for nothing else.

use std::cell::RefCell;
use std::io::{Error, Result};
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Globalization::GetUserDefaultGeoName;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Time::{
    GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW,
    PostQuitMessage, RegisterClassW, MSG, WM_CLOSE, WM_DESTROY, WM_TIMECHANGE, WNDCLASSW, WS_POPUP,
};

/// `ucal_getTimeZoneIDForWindowsID` of `ucal.h`.
type ToIana = unsafe extern "C" fn(
    windows: *const u16,
    length: i32,
    region: *const u8,
    into: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The function of Windows' own ICU. It stays loaded: it is part of Windows.
fn to_iana() -> Option<ToIana> {
    // SAFETY: a name that ends with a zero, which is looked for in Windows' own folder alone.
    let icu = unsafe {
        let name = wide("icu.dll");
        LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if icu.is_null() {
        return None;
    }
    // SAFETY: a name that ends with a zero, of a library that is loaded.
    let found = unsafe { GetProcAddress(icu, c"ucal_getTimeZoneIDForWindowsID".as_ptr().cast()) }?;
    // SAFETY: the function that ICU documents by this name has this type.
    Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, ToIana>(found) })
}

/// The two letters of the country that the user lives in, with a zero at the end. Without one the name is that of the
/// whole zone.
fn country() -> Vec<u8> {
    let mut name = [0u16; 16];
    // SAFETY: room of as many letters as is said.
    let length = unsafe { GetUserDefaultGeoName(name.as_mut_ptr(), name.len() as i32) };
    let length = usize::try_from(length).unwrap_or(0).min(name.len());
    let mut name = String::from_utf16_lossy(&name[..length]).into_bytes();
    name.retain(|byte| *byte != 0);
    name.push(0);
    name
}

pub(super) fn now() -> Option<String> {
    // SAFETY: plain data, for which zero is a value, that the call fills in.
    let zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe {
        let mut zone = std::mem::zeroed();
        if GetDynamicTimeZoneInformation(&mut zone) == TIME_ZONE_ID_INVALID {
            return None;
        }
        zone
    };
    let key = &zone.TimeZoneKeyName;
    let key = &key[..key.iter().position(|unit| *unit == 0)?];
    let to_iana = to_iana()?;
    let country = country();
    let mut name = [0u16; super::LONGEST];
    let mut status = 0;
    // SAFETY: a text of the length that is said, one that ends with a zero, and room of as many letters as is said.
    let length = unsafe {
        to_iana(
            key.as_ptr(),
            key.len() as i32,
            country.as_ptr(),
            name.as_mut_ptr(),
            name.len() as i32,
            &mut status,
        )
    };
    // More than zero is a failure. None is no name, as of a zone that somebody made.
    let length = usize::try_from(length).ok().filter(|_| status <= 0)?;
    let name = name.get(..length).filter(|name| !name.is_empty())?;
    String::from_utf16(name).ok()
}

thread_local! {
    /// What the window of this thread calls.
    static CHANGED: RefCell<Option<Box<dyn Fn() + Send + Sync>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn answer(
    window: HWND,
    message: u32,
    word: WPARAM,
    more: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMECHANGE => {
            CHANGED.with_borrow(|changed| {
                if let Some(changed) = changed {
                    changed();
                }
            });
            0
        }
        WM_CLOSE => {
            // SAFETY: the window of this thread.
            unsafe { DestroyWindow(window) };
            0
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's loop.
            unsafe { PostQuitMessage(0) };
            0
        }
        // SAFETY: what Windows gave.
        _ => unsafe { DefWindowProcW(window, message, word, more) },
    }
}

/// Makes the window on this thread.
fn window() -> Result<HWND> {
    let class = wide("dsx-time-zone");
    // SAFETY: the texts end with a zero and live across the calls, and the class lives as long as the process. A class
    // that is there already is the same one.
    let window = unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(answer),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        });
        let nobody = std::ptr::null_mut();
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            nobody,
            nobody,
            module,
            std::ptr::null(),
        )
    };
    match window.is_null() {
        true => Err(Error::last_os_error()),
        false => Ok(window),
    }
}

pub(super) struct Watch {
    /// The window, as a number: another thread only posts to it.
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    pub(super) fn new(changed: Box<dyn Fn() + Send + Sync>) -> Result<Self> {
        let (made, is_made) = mpsc::channel();
        let run = move || {
            CHANGED.set(Some(changed));
            let window = window();
            let is_there = window.is_ok();
            let _ = made.send(window.map(|window| window as isize));
            if !is_there {
                return;
            }
            loop {
                // SAFETY: plain data that Windows fills in, on the thread of the window.
                unsafe {
                    let mut message: MSG = std::mem::zeroed();
                    if GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) <= 0 {
                        return;
                    }
                    DispatchMessageW(&message);
                }
            }
        };
        let thread = std::thread::Builder::new()
            .name("time zone".into())
            .spawn(run)?;
        let ended = |_| Error::other("the thread of the window ended");
        Ok(Self {
            window: is_made.recv().map_err(ended)??,
            thread: Some(thread),
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: the window is there until it hears this.
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
