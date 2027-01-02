//! What a window looks like when Windows prints it, on the desktop of whoever runs the tests.
#![cfg(windows)]

use std::ptr::{null, null_mut};

use dsw_guest_windows::printed::{places, print};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, UpdateWindow, PAINTSTRUCT,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetWindowLongPtrW, PeekMessageW, RegisterClassW, SetWindowLongPtrW, SetWindowPos,
    GWLP_USERDATA, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WM_PAINT, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

/// Each window is one colour, as Windows has them: red is the lowest byte.
unsafe extern "system" fn does(window: HWND, what: u32, one: WPARAM, other: LPARAM) -> LRESULT {
    // SAFETY: what Windows gave for a window of this thread's.
    unsafe {
        if what != WM_PAINT {
            return DefWindowProcW(window, what, one, other);
        }
        let mut paint = PAINTSTRUCT::default();
        let into = BeginPaint(window, &mut paint);
        let brush = CreateSolidBrush(GetWindowLongPtrW(window, GWLP_USERDATA) as u32);
        let mut all = RECT::default();
        GetClientRect(window, &mut all);
        FillRect(into, &all, brush);
        DeleteObject(brush);
        EndPaint(window, &paint);
        0
    }
}

fn goes_on() {
    let mut message = MSG::default();
    // SAFETY: a place for a message of this thread's windows.
    unsafe {
        while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&message);
        }
    }
}

fn window(at: [i32; 4], colour: u32) -> HWND {
    // SAFETY: the class is there, and the texts end with a zero.
    unsafe {
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("dsw-printed-window"),
            w!("printed"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            at[0],
            at[1],
            at[2],
            at[3],
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!window.is_null());
        SetWindowLongPtrW(window, GWLP_USERDATA, colour as isize);
        windows_sys::Win32::Graphics::Gdi::InvalidateRect(window, null(), 1);
        UpdateWindow(window);
        goes_on();
        window
    }
}

#[test]
#[ignore = "shows a window"]
fn w_fr5_a_window_is_printed_whole_and_alone_wherever_it_is_and_whatever_covers_it() {
    let class = WNDCLASSW {
        lpfnWndProc: Some(does),
        lpszClassName: w!("dsw-printed-window"),
        ..Default::default()
    };
    // SAFETY: a name that ends with a zero, and a function of this program.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        assert_ne!(RegisterClassW(&class), 0);
    }
    let (green, red) = (0x0020_C020, 0x0020_20E0);
    let below = window([100, 100, 500, 400], green);
    let above = window([300, 250, 500, 400], red);
    // Right after the window came, as the agent asks.
    let is_green = || {
        let (whole, seen) = places(below as _).unwrap();
        assert!(seen[0] >= whole[0] && seen[2] <= whole[2] && seen[3] <= whole[3]);
        let image = print(below as _).unwrap();
        let (width, height) = image.size;
        assert_eq!(
            [width as i32, height as i32],
            [seen[2] - seen[0], seen[3] - seen[1]]
        );
        let point = |x: u32, y: u32| {
            let at = (y * width + x) as usize * 4;
            [
                image.bytes[at],
                image.bytes[at + 1],
                image.bytes[at + 2],
                image.bytes[at + 3],
            ]
        };
        // Blue, green, red: at the left, and at the right below, where the other window covers it.
        for (x, y) in [
            (20, height / 2),
            (width - 20, height - 20),
            (width / 2, height / 2),
        ] {
            assert_eq!(
                point(x, y),
                [0x20, 0xC0, 0x20, 0xFF],
                "at {x}, {y} of {width} by {height}"
            );
        }
    };
    is_green();
    // Right after it was moved as well.
    // SAFETY: a window of this thread's.
    unsafe {
        let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(below, null_mut(), 260, 180, 0, 0, how);
    }
    goes_on();
    is_green();
    // SAFETY: windows of this thread's.
    unsafe {
        DestroyWindow(above);
        DestroyWindow(below);
    }
    assert!(print(below as _).is_none());
}
