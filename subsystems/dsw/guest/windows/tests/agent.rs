//! The agent as it is, on the desktop of whoever runs the tests: what it says of a window that comes, changes and goes.
#![cfg(windows)]

use std::os::windows::io::{AsHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use dsw_guest_windows::pipe::{hear, tell};
use dsx_base::background_process::{pipe, start, Console, Start};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::window_call::Call;
use dsx_guest_windows::types::WindowUpdated;
use dsx_guest_windows::{checked, decode, encode};
use dsx_protocol::control::RequestTaskFrame;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    SetWindowPos, SetWindowTextW, ShowWindow, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SW_MINIMIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

/// What of `heard` is the first that `is` takes. This thread's own windows go on meanwhile.
fn until<T>(heard: &Receiver<Body>, is: impl Fn(Body) -> Option<T>) -> T {
    let mut message = MSG::default();
    let mut other = Vec::new();
    for _ in 0..1000 {
        // SAFETY: a place for a message of this thread's windows.
        unsafe {
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
        if let Ok(body) = heard.recv_timeout(Duration::from_millis(20)) {
            if let Some(found) = is(body.clone()) {
                return found;
            }
            other.push(body);
        }
    }
    panic!("the agent does not say it, but {other:#?}");
}

unsafe extern "system" fn window_does(
    window: HWND,
    what: u32,
    one: WPARAM,
    other: LPARAM,
) -> LRESULT {
    // SAFETY: what Windows gave, handed on.
    unsafe { DefWindowProcW(window, what, one, other) }
}

fn called(body: Body, title: &str) -> Option<WindowUpdated> {
    match body {
        Body::WindowUpdated(told) if told.window.as_ref()?.label == title => Some(told),
        _ => None,
    }
}

#[test]
#[ignore = "shows a window"]
fn w_fr5_the_agent_tells_of_a_window_that_comes_changes_and_goes() {
    let (mut from, into) = pipe().unwrap();
    // The agent tells of the windows of one job alone. Here this test is the program that was opened.
    // SAFETY: a job of this test's own, and this very process.
    let job = unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        assert_ne!(AssignProcessToJobObject(job, GetCurrentProcess()), 0);
        OwnedHandle::from_raw_handle(job)
    };
    let (hears, mut tells) = pipe().unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_dswagent"));
    let agent = start(&Start {
        program,
        line: "dswagent",
        folder: None,
        env: &[],
        streams: [
            Some(hears.as_handle()),
            Some(into.as_handle()),
            Some(job.as_handle()),
        ],
        console: Console::None,
        token: None,
        under: None,
    })
    .unwrap();
    drop(into);
    let (says, heard) = channel();
    let hears = std::thread::spawn(move || {
        // First which job it is.
        assert_eq!(hear(&mut from).unwrap().unwrap().len(), 8);
        while let Ok(Some(message)) = hear(&mut from) {
            let body = decode(&message).unwrap();
            let is_known = checked::news(&body).or_else(|_| checked::picture(&body));
            is_known.unwrap();
            if says.send(body).is_err() {
                break;
            }
        }
    });
    // One as an app has it, which leaves to Windows what it does not see to itself. Those of Windows' own parts tell of
    // less.
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_does),
        lpszClassName: w!("dsw-test-window"),
        ..Default::default()
    };
    // SAFETY: a name that ends with a zero, and a function of this program.
    assert_ne!(unsafe { RegisterClassW(&class) }, 0);
    // SAFETY: a window of the class above, of this thread's.
    let window = unsafe {
        CreateWindowExW(
            0,
            w!("dsw-test-window"),
            w!("first name"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            100,
            100,
            400,
            300,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!window.is_null());
    let first = until(&heard, |body| called(body, "first name"));
    assert_eq!((first.parent_id, first.process_id), (0, std::process::id()));
    let first = first.window.unwrap();
    let id = first.task_id;
    assert!(first.package_name.to_lowercase().ends_with(".exe"));
    let orders = |body| match body {
        Body::WindowOrder(order) => order.window_ids.contains(&id).then_some(()),
        _ => None,
    };
    until(&heard, orders);
    // The host wants its picture. Where Windows draws without a processor for graphics there is none of the window alone,
    // and the agent says where it is now, by which the host takes it from the screen.
    let wants = Body::RequestFrame(RequestTaskFrame { task_id: id });
    tell(&mut tells, &encode(wants)).unwrap();
    let shows = |body| match body {
        Body::MemoryFrame(frame) => (frame.display_id == id as u32).then_some(()),
        Body::GuestSays(said) => {
            println!("{}", said.what);
            Some(())
        }
        _ => None,
    };
    until(&heard, shows);
    // SAFETY: the window is this thread's.
    unsafe { SetWindowTextW(window, w!("other name")) };
    let other = until(&heard, |body| called(body, "other name"));
    assert_eq!(other.window.unwrap().task_id, id);
    let left = first.bounds.unwrap().left;
    // SAFETY: as above.
    unsafe {
        let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(window, std::ptr::null_mut(), 130, 100, 0, 0, how);
    }
    let is_moved = |body| {
        let told = called(body, "other name")?;
        (told.window?.bounds?.left == left + 30).then_some(())
    };
    until(&heard, is_moved);
    // SAFETY: as above.
    unsafe { ShowWindow(window, SW_MINIMIZE) };
    let is_away = |body| match body {
        Body::WindowCall(asked) if asked.window_id == id => {
            (asked.call == Some(Call::Minimize(true))).then_some(())
        }
        _ => None,
    };
    until(&heard, is_away);
    // SAFETY: as above.
    unsafe { DestroyWindow(window) };
    let is_gone = |body| match body {
        Body::WindowRemoved(gone) => (gone.task_id == id).then_some(()),
        _ => None,
    };
    until(&heard, is_gone);
    drop(tells);
    agent.kill().unwrap();
    hears.join().unwrap();
}
