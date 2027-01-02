//! Has the windows of this session follow those of the host ([`dsw_guest_windows::arrange`]), and tells when the user begins
//! to drag one: the host does that itself then, as with any window of its own.

use std::cell::Cell;
use std::collections::HashMap;
use std::ptr::null_mut;

use dsw_guest_windows::arrange::{changes, for_windows, Do, Is, Screen};
use dsw_guest_windows::placed::places;
use dsw_guest_windows::pointer::picture;
use dsw_guest_windows::seen::{Handle, Kind};
use dsx_guest_windows::checked::LARGEST_POINTER;
use dsx_guest_windows::types::window_call::Call;
use dsx_guest_windows::types::{CursorImage, CursorShape, Edge, Monitors, WindowConfigure};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetObjectW,
    SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How long a window has to say what is under the pointer.
const ANSWERS: u32 = 500;

/// A window of this program's that nobody sees. It is the one in front while the user is in none of the apps': their menus
/// close then and their carets stop, as when another program of the desktop is in front.
struct Nobody(HWND);

impl Nobody {
    fn new() -> Nobody {
        // SAFETY: a class of Windows' own, no text, and no window that this one belongs to.
        Nobody(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                windows_sys::core::w!("STATIC"),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        })
    }
}

pub struct Led {
    monitors: Monitors,
    /// What the host said last of each.
    said: HashMap<Handle, WindowConfigure>,
    /// The window that the user is in by the host.
    front: Option<Handle>,
    nobody: Nobody,
    is_front_new: Cell<bool>,
}

/// As much of this screen as there is.
fn screen() -> Screen {
    // SAFETY: only questions.
    unsafe {
        Screen {
            size: (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)),
            dpi: GetDpiForSystem(),
        }
    }
}

fn is(window: HWND) -> Is {
    let (whole, seen) = places(window as Handle).unwrap_or_default();
    // SAFETY: only questions about a window, which may be gone.
    unsafe {
        Is {
            seen,
            whole,
            is_minimized: IsIconic(window) != 0,
            is_maximized: IsZoomed(window) != 0,
            can_be_maximized: GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_MAXIMIZEBOX != 0,
        }
    }
}

/// Has windows that fill the screen fill this part of it, so that they are as large as on the host. Nothing is written down.
pub fn windows_fill([left, top, right, bottom]: [i32; 4]) {
    let mut at = RECT {
        left,
        top,
        right,
        bottom,
    };
    // SAFETY: a place on the screen, which is read during the call.
    unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, (&raw mut at).cast(), SPIF_SENDCHANGE) };
}

impl Led {
    pub fn new() -> Led {
        // The host says which window the user is in, and Windows lets no program change that while the user is in another
        // one's, unless this is so. It holds for this session alone and is not written down.
        // SAFETY: the time is the value itself, and nothing is read from it.
        unsafe { SystemParametersInfoW(SPI_SETFOREGROUNDLOCKTIMEOUT, 0, null_mut(), 0) };
        Led {
            monitors: Monitors::default(),
            said: HashMap::new(),
            front: None,
            nobody: Nobody::new(),
            is_front_new: Cell::new(false),
        }
    }

    /// The host's monitors are these now.
    pub fn monitors(&mut self, monitors: Monitors) {
        if let Some(work) = for_windows(&monitors, &screen()) {
            windows_fill(work);
        }
        self.monitors = monitors;
    }

    /// Only these windows are there still.
    pub fn keep(&mut self, has: impl Fn(Handle) -> bool) {
        self.said.retain(|window, _| has(*window));
        self.front = self.front.filter(|window| has(*window));
    }

    /// The host's window for `handle` is `now`.
    pub fn follow(&mut self, handle: Handle, now: WindowConfigure) {
        let before = self.said.insert(handle, now).unwrap_or_default();
        let window = handle as HWND;
        for one in changes(&before, &now, &is(window), &self.monitors, &screen()) {
            // SAFETY: a window that may be gone, which fails then. None of these waits for its program.
            unsafe {
                match one {
                    Do::Restore => {
                        ShowWindowAsync(window, SW_RESTORE);
                    }
                    Do::Maximize => {
                        ShowWindowAsync(window, SW_MAXIMIZE);
                    }
                    Do::Put([left, top, right, bottom]) => {
                        let how =
                            SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
                        let (width, height) = (right - left, bottom - top);
                        SetWindowPos(window, null_mut(), left, top, width, height, how);
                    }
                    Do::Front(true) => {
                        self.front = Some(handle);
                        self.is_front_new.set(true);
                    }
                    Do::Front(false) => {
                        if self.front == Some(handle) {
                            self.front = None;
                            self.is_front_new.set(true);
                        }
                    }
                }
            }
        }
    }

    /// Whether [`Led::settle`] has something to do.
    pub fn is_to_settle(&self) -> bool {
        self.is_front_new.get()
    }

    /// Brings the window to the front that the user is in now. Only when all is heard that the host said at once: it leaves
    /// one window and goes into another in two words.
    pub fn settle(&self) {
        if !self.is_front_new.take() {
            return;
        }
        // SAFETY: windows that may be gone, which fails then.
        unsafe {
            match self.front {
                Some(handle) => {
                    let window = handle as HWND;
                    // A dialog that has its window wait is the one to be in.
                    let last = GetLastActivePopup(window);
                    let to = if last.is_null() { window } else { last };
                    if GetForegroundWindow() != to {
                        SetForegroundWindow(to);
                    }
                }
                None => {
                    SetForegroundWindow(self.nobody.0);
                }
            }
        }
    }
}

/// The user asked to close the window.
pub fn close(window: Handle) {
    // SAFETY: a message of numbers alone to a window that may be gone.
    unsafe { PostMessageW(window as HWND, WM_CLOSE, 0, 0) };
}

/// Windows began to move or size `window` with the pointer, or by its menu. What the host is asked for instead, if the
/// button is still down: then Windows' own way of it ends here.
pub fn dragged(window: HWND) -> Option<Call> {
    let mut at = POINT::default();
    let mut hit = 0;
    // SAFETY: places for what is answered, and a window that may be gone.
    unsafe {
        let button = match GetSystemMetrics(SM_SWAPBUTTON) {
            0 => VK_LBUTTON,
            _ => VK_RBUTTON,
        };
        if GetAsyncKeyState(i32::from(button)) >= 0 || GetCursorPos(&mut at) == 0 {
            return None;
        }
        let place = (at.y as u16 as u32) << 16 | u32::from(at.x as u16);
        let (what, how) = (WM_NCHITTEST, SMTO_ABORTIFHUNG);
        let place = place as i32 as LPARAM;
        if SendMessageTimeoutW(window, what, 0, place, how, ANSWERS, &mut hit) == 0 {
            return None;
        }
    }
    let call = match hit as u32 {
        HTLEFT => Call::Resize(Edge::Left.into()),
        HTRIGHT => Call::Resize(Edge::Right.into()),
        HTTOP => Call::Resize(Edge::Top.into()),
        HTBOTTOM => Call::Resize(Edge::Bottom.into()),
        HTTOPLEFT => Call::Resize(Edge::TopLeft.into()),
        HTTOPRIGHT => Call::Resize(Edge::TopRight.into()),
        HTBOTTOMLEFT => Call::Resize(Edge::BottomLeft.into()),
        HTBOTTOMRIGHT => Call::Resize(Edge::BottomRight.into()),
        // An app may have its window moved by any part of it.
        _ => Call::Move(true),
    };
    // SAFETY: as above.
    unsafe { PostMessageW(window, WM_CANCELMODE, 0, 0) };
    Some(call)
}

/// The pointer `of` as Windows draws it on points that are all `behind`.
fn drawn(of: HCURSOR, (width, height): (i32, i32), behind: u8) -> Option<Vec<u8>> {
    let about = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // The first line is the uppermost.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let len = width as usize * height as usize * 4;
    let mut points = null_mut();
    // SAFETY: a picture of this function's own with as many points as said, which are read before it is given back. The
    // pointer may be gone, and then nothing is drawn.
    unsafe {
        let into = CreateCompatibleDC(null_mut());
        if into.is_null() {
            return None;
        }
        let made = CreateDIBSection(into, &about, DIB_RGB_COLORS, &mut points, null_mut(), 0);
        let mut all = None;
        if !made.is_null() && !points.is_null() {
            let before = SelectObject(into, made);
            points.cast::<u8>().write_bytes(behind, len);
            let is_drawn = DrawIconEx(into, 0, 0, of, width, height, 0, null_mut(), DI_NORMAL);
            GdiFlush();
            if is_drawn != 0 {
                all = Some(std::slice::from_raw_parts(points.cast::<u8>(), len).to_vec());
            }
            SelectObject(into, before);
        }
        if !made.is_null() {
            DeleteObject(made);
        }
        DeleteDC(into);
        all
    }
}

/// The picture of a pointer that is none of Windows' own. `None` for one that is gone or larger than any may be.
fn own_picture(of: HCURSOR) -> Option<CursorImage> {
    let (mut about, mut mask) = (ICONINFO::default(), BITMAP::default());
    // SAFETY: a pointer that may be gone, room of the sizes said, and the two pictures are this function's to give back.
    unsafe {
        if GetIconInfo(of, &mut about) == 0 {
            return None;
        }
        let len = size_of::<BITMAP>() as i32;
        let is_told = GetObjectW(about.hbmMask, len, (&raw mut mask).cast());
        DeleteObject(about.hbmMask);
        if !about.hbmColor.is_null() {
            DeleteObject(about.hbmColor);
        } else {
            // One without colours has its two masks in one picture, one above the other.
            mask.bmHeight /= 2;
        }
        if is_told == 0 {
            return None;
        }
    }
    let size = (mask.bmWidth, mask.bmHeight);
    let side = |side: i32| {
        let side = u32::try_from(side).ok();
        side.filter(|side| (1..=LARGEST_POINTER).contains(side))
    };
    let (width, height) = (side(size.0)?, side(size.1)?);
    Some(CursorImage {
        width,
        height,
        hot_x: about.xHotspot as i32,
        hot_y: about.yHotspot as i32,
        rgba: picture(&drawn(of, size, 0)?, &drawn(of, size, 255)?).into(),
    })
}

/// What the pointer looks like now, and the window that it is over. With the picture, where it is an app's own.
pub fn pointer() -> Option<(HWND, CursorShape, Option<CursorImage>)> {
    let mut now = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a place for what is answered, of the size said.
    let window = unsafe {
        if GetCursorInfo(&mut now) == 0 {
            return None;
        }
        GetAncestor(WindowFromPoint(now.ptScreenPos), GA_ROOT)
    };
    if now.flags & CURSOR_SHOWING == 0 {
        return Some((window, CursorShape::Hidden, None));
    }
    let known = [
        (IDC_ARROW, CursorShape::Default),
        (IDC_IBEAM, CursorShape::Text),
        (IDC_WAIT, CursorShape::Wait),
        (IDC_CROSS, CursorShape::Crosshair),
        (IDC_SIZENWSE, CursorShape::NwseResize),
        (IDC_SIZENESW, CursorShape::NeswResize),
        (IDC_SIZEWE, CursorShape::EwResize),
        (IDC_SIZENS, CursorShape::NsResize),
        (IDC_SIZEALL, CursorShape::AllScroll),
        (IDC_NO, CursorShape::NotAllowed),
        (IDC_HAND, CursorShape::Pointer),
        (IDC_APPSTARTING, CursorShape::Progress),
        (IDC_HELP, CursorShape::Help),
    ];
    let mut known = known.into_iter();
    // SAFETY: names of Windows' own pointers, which every program has in common.
    let shape = known.find(|(name, _)| unsafe { LoadCursorW(null_mut(), *name) } == now.hCursor);
    if let Some((_, shape)) = shape {
        return Some((window, shape, None));
    }
    // One whose picture there is none of is shown as the arrow.
    Some(match own_picture(now.hCursor) {
        Some(image) => (window, CursorShape::Image, Some(image)),
        None => (window, CursorShape::Default, None),
    })
}

/// The window that `window`, of the kind `kind`, belongs to, though Windows does not say so: the list of a box that opens
/// and the like belong to nothing, and are of the window that their program's thread is in.
pub fn owner(window: HWND, kind: &Kind) -> Handle {
    if kind.owner != 0 || kind.has_button() {
        return kind.owner;
    }
    let mut about = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a window that may be gone, and a place for what is answered, of the size said.
    unsafe {
        let thread = GetWindowThreadProcessId(window, null_mut());
        if thread == 0 || GetGUIThreadInfo(thread, &mut about) == 0 {
            return 0;
        }
    }
    match about.hwndActive == window {
        true => 0,
        false => about.hwndActive as Handle,
    }
}
