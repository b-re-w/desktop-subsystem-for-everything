//! Asks Windows where a window is, and has it print what the window looks like.
//!
//! Windows captures a window for another program only where there is a processor for graphics: without one it refuses, or
//! its service for that ends each time. It prints one at any time, whole and whatever covers it, but tells nobody when there
//! is something new. So that is done when whoever shows the guest's screen sees something new there.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, MonitorFromWindow,
    SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsHungAppWindow, IsIconic, PW_RENDERFULLCONTENT,
};

use crate::frame::{seen, Place};
use crate::seen::Handle;

/// The longest side of a picture that is printed.
const LONGEST: i32 = 1 << 14;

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

/// Memory that Windows draws into: a picture, four bytes a point, line after line from the top.
struct Canvas {
    into: HDC,
    picture: HBITMAP,
    before: HGDIOBJ,
    bytes: *mut u8,
    size: (i32, i32),
}

impl Canvas {
    fn new((width, height): (i32, i32)) -> Option<Canvas> {
        if !(1..=LONGEST).contains(&width) || !(1..=LONGEST).contains(&height) {
            return None;
        }
        let about = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // From the top.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bytes: *mut c_void = null_mut();
        // SAFETY: a description of a picture, and a place for where its memory is. What was made is given back where the
        // rest fails.
        unsafe {
            let into = CreateCompatibleDC(null_mut());
            if into.is_null() {
                return None;
            }
            let picture = CreateDIBSection(into, &about, DIB_RGB_COLORS, &mut bytes, null_mut(), 0);
            if picture.is_null() {
                DeleteDC(into);
                return None;
            }
            Some(Canvas {
                into,
                picture,
                before: SelectObject(into, picture),
                bytes: bytes.cast(),
                size: (width, height),
            })
        }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the picture has so many bytes and is there as long as this. What was asked for before is drawn by now.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bytes, self.size.0 as usize * self.size.1 as usize * 4)
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: both are this one's, and the picture is in use no more once the one before is back.
        unsafe {
            SelectObject(self.into, self.before);
            DeleteObject(self.picture);
            DeleteDC(self.into);
        }
    }
}

/// A window as it looked, without its edges.
pub struct Image {
    pub size: (u32, u32),
    /// Blue, green, red, and that it covers all behind it.
    pub bytes: Vec<u8>,
}

/// What the window looks like now. `None` for one that has no picture: it is gone, minimized, or its program does not
/// answer.
pub fn print(handle: Handle) -> Option<Image> {
    let window = handle as HWND;
    // SAFETY: only questions about a window, which may be gone.
    if unsafe { IsHungAppWindow(window) != 0 || IsIconic(window) != 0 } {
        return None;
    }
    // A program that knows nothing of scales draws for none, and Windows makes it larger on the screen. It is printed as the
    // program drew it.
    // SAFETY: the context of a window, or none, which changes nothing. It is put back.
    let own = unsafe {
        let before = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(window));
        let own = whole(window).and_then(|at| Canvas::new((at[2] - at[0], at[3] - at[1])));
        let own = own.filter(|own| PrintWindow(window, own.into, PW_RENDERFULLCONTENT) != 0);
        if !before.is_null() {
            SetThreadDpiAwarenessContext(before);
        }
        own?
    };
    let (whole, seen) = places(handle)?;
    let size = (whole[2] - whole[0], whole[3] - whole[1]);
    let shown = match own.size == size {
        true => own,
        false => {
            let large = Canvas::new(size)?;
            // SAFETY: two pictures of the sizes said.
            let is_done = unsafe {
                SetStretchBltMode(large.into, HALFTONE);
                let (width, height) = own.size;
                StretchBlt(
                    large.into, 0, 0, size.0, size.1, own.into, 0, 0, width, height, SRCCOPY,
                )
            };
            if is_done == 0 {
                return None;
            }
            large
        }
    };
    let (width, height) = (seen[2] - seen[0], seen[3] - seen[1]);
    if width <= 0 || height <= 0 {
        return None;
    }
    let (left, top) = (seen[0] - whole[0], seen[1] - whole[1]);
    let lines = shown.bytes().chunks_exact(size.0 as usize * 4);
    let mut bytes = Vec::with_capacity(width as usize * height as usize * 4);
    for line in lines.skip(top as usize).take(height as usize) {
        bytes.extend_from_slice(&line[left as usize * 4..(left + width) as usize * 4]);
    }
    // What draws so says nothing of how much it covers.
    bytes
        .iter_mut()
        .skip(3)
        .step_by(4)
        .for_each(|one| *one = 0xFF);
    Some(Image {
        size: (width as u32, height as u32),
        bytes,
    })
}

/// What a window looked like when it was last printed.
#[derive(Default)]
struct Printed {
    /// It is to be printed, and is not yet.
    is_asked: bool,
    /// Nobody took it yet. `None` inside where there was nothing to print.
    last: Option<Option<Image>>,
}

/// The pictures of one window, each when it is asked for.
#[derive(Clone)]
pub struct Prints {
    window: Handle,
    printed: Arc<Mutex<Printed>>,
}

impl Prints {
    /// What was printed since, if anything was asked for.
    pub fn take(&self) -> Option<Option<Image>> {
        let mut printed = self.printed.lock().unwrap_or_else(PoisonError::into_inner);
        printed.last.take()
    }
}

/// Prints windows in a thread of its own, since a program may take its time. Without it the thread ends.
pub struct Printer(Sender<Prints>);

impl Printer {
    /// `heard` is told of each window that was printed.
    pub fn new(heard: impl Fn(Handle) + Send + 'static) -> std::io::Result<Printer> {
        let (asks, asked) = channel::<Prints>();
        let thread = std::thread::Builder::new().name("dsw-print".to_owned());
        thread.spawn(move || {
            while let Ok(one) = asked.recv() {
                let locked = || one.printed.lock().unwrap_or_else(PoisonError::into_inner);
                // From here on what is new asks again.
                locked().is_asked = false;
                let image = print(one.window);
                locked().last = Some(image);
                heard(one.window);
            }
        })?;
        Ok(Printer(asks))
    }

    pub fn of(&self, window: Handle) -> Prints {
        Prints {
            window,
            printed: Arc::default(),
        }
    }

    /// Has the window printed as it looks from now on.
    pub fn ask(&self, prints: &Prints) {
        let mut printed = prints
            .printed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !std::mem::replace(&mut printed.is_asked, true) {
            let _ = self.0.send(prints.clone());
        }
    }
}
