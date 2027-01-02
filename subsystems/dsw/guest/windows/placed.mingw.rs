//! Asks Windows where a window is as the user sees it.

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::frame::{seen, Place};
use crate::seen::Handle;

fn whole(window: HWND) -> Option<Place> {
    let mut at = RECT::default();
    // SAFETY: a window that may be gone, and a place for the answer.
    let is_there = unsafe { GetWindowRect(window, &mut at) } != 0;
    is_there.then_some([at.left, at.top, at.right, at.bottom])
}

/// Where the window is with the edges that only take the pointer, and as the user sees it.
pub fn places(window: Handle) -> Option<(Place, Place)> {
    let window = window as HWND;
    /// How many pictures of the screen the compositor may need to hear of what the window did last.
    const TIMES: usize = 3;
    let (mut dpi, mut other) = (96, 96);
    // SAFETY: a window that may be gone, and places for the answers.
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut other);
    }
    for _ in 0..TIMES {
        let mut at = RECT::default();
        // SAFETY: a window that may be gone, and room of the size said.
        let asked = unsafe {
            let (what, len) = (DWMWA_EXTENDED_FRAME_BOUNDS as u32, size_of::<RECT>() as u32);
            DwmGetWindowAttribute(window, what, (&raw mut at).cast(), len)
        };
        // After the other one, so that a window that moves meanwhile is asked for once more.
        let now = whole(window)?;
        if asked != 0 {
            return Some((now, now));
        }
        if let Some(inside) = seen(now, [at.left, at.top, at.right, at.bottom], dpi) {
            return Some((now, inside));
        }
        // SAFETY: waits for the next picture of the screen.
        if unsafe { DwmFlush() } != 0 {
            break;
        }
    }
    let now = whole(window)?;
    Some((now, now))
}

/// Returns when the screen shows what the windows did until now.
pub fn is_drawn() {
    // SAFETY: takes nothing. Where there is no compositor, there is nothing to wait for.
    unsafe { DwmFlush() };
}
