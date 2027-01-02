//! The window manager and an app's window program as they are, on the desktop of whoever runs the tests. This test is the
//! kernel's process and its guest: it says what a guest says of a window, with a picture in memory that it lends.
#![cfg(windows)]

use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use dsw_host::windows::names::WINDOW_NAMES;
use dsw_link::windows::{accept_manager, hear, FromManager};
use dsx_base::background_process::{spawn, Background};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{LentBuffer, MemoryFrame, MemoryLayer, WindowOrder, WindowUpdated};
use dsx_memory::{Lent, Pool, PAGE};
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_protocol::control::{Rect, TaskRemoved, TaskUpdated};
use dsx_transport::Listener;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowRect, IsWindow, PostMessageW, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, WM_CLOSE,
};

const WAITS: Duration = Duration::from_secs(60);
const SIZE: (i32, i32) = (400, 300);

/// What of `heard` is the first that `is` takes.
fn until<T>(heard: &Receiver<FromManager>, what: &str, is: impl Fn(&Body) -> Option<T>) -> T {
    let mut other = Vec::new();
    loop {
        match heard.recv_timeout(WAITS) {
            Ok(FromManager::Said(body)) => match is(&body) {
                Some(found) => return found,
                None => other.push(body),
            },
            Ok(FromManager::Did(_)) => {}
            Err(why) => panic!("the window manager does not say {what} ({why}), but {other:#?}"),
        }
    }
}

#[test]
#[ignore = "shows a window"]
fn w_fr5_a_window_of_the_guests_is_one_here_with_its_picture_and_closes_when_the_guest_says_so() {
    let folder = std::env::temp_dir().join(format!("dsw-windows-{}", std::process::id()));
    std::env::set_var("DSW_FOLDER", &folder);
    let place = format!(r"\\.\pipe\dsw-test-{}", std::process::id());
    let mut listener = LinkListener::bind(&place, Carries::Frames, None).unwrap();
    let mut begins = Background::new(env!("CARGO_BIN_EXE_dsw-wm"));
    let words = [
        "--place",
        &place,
        "--kernel",
        &std::process::id().to_string(),
    ];
    begins.args = words.map(str::to_owned).to_vec();
    let program = spawn(&begins).unwrap();
    // The one that `dsw-wm` starts is beside it.
    assert!(std::path::Path::new(env!("CARGO_BIN_EXE_dsw-app-window")).is_file());
    let mut manager = listener.accept(Some(WAITS)).unwrap();
    let mut says = accept_manager(&mut *manager).unwrap();
    let leave = manager.closer().unwrap();
    let (tells, heard) = channel();
    std::thread::spawn(move || {
        while let Ok(one) = hear(&mut *manager) {
            if tells.send(one).is_err() {
                break;
            }
        }
    });

    let bounds = |(width, height): (i32, i32)| {
        Some(Rect {
            left: 50,
            top: 60,
            right: 50 + width,
            bottom: 60 + height,
        })
    };
    let window = |size| {
        Body::WindowUpdated(WindowUpdated {
            window: Some(TaskUpdated {
                task_id: 3,
                bounds: bounds(size),
                package_name: r"C:\Windows\System32\dsw-test.exe".to_owned(),
                label: "a window of the guest's".to_owned(),
                focused: true,
                density_dpi: 96,
                ..TaskUpdated::default()
            }),
            app_draws_frame: true,
            process_id: 4,
            ..WindowUpdated::default()
        })
    };
    assert!(says.say(window(SIZE)));
    assert!(says.say(Body::WindowOrder(WindowOrder {
        window_ids: vec![3],
    })));
    // Its pages are in the memory the other way around, as a guest's lie anywhere.
    let len = (SIZE.0 as u64 * SIZE.1 as u64 * 4).next_multiple_of(PAGE);
    let memory = Pool::create(16 << 20).unwrap();
    memory.commit(0, len).unwrap();
    let pages: Vec<u64> = (0..len / PAGE).rev().map(|page| page * PAGE).collect();
    let red = [0u8, 0, 0xFF, 0xFF].repeat(PAGE as usize / 4);
    pages
        .iter()
        .for_each(|page| memory.write(*page, &red).unwrap());
    let lent = Lent::new(&memory, 0, &pages).unwrap();
    assert!(says.lend(&lent.to_bytes()));
    assert!(says.say(Body::LentBuffer(LentBuffer {
        image: 1,
        length: len,
        stride: SIZE.0 as u32 * 4,
        width: SIZE.0 as u32,
        height: SIZE.1 as u32,
        fourcc: u32::from_le_bytes(*b"AR24"),
        ..LentBuffer::default()
    })));
    let whole = Rect {
        right: SIZE.0,
        bottom: SIZE.1,
        ..Rect::default()
    };
    assert!(says.say(Body::MemoryFrame(MemoryFrame {
        display_id: 3,
        frame: 1,
        width: SIZE.0 as u32,
        height: SIZE.1 as u32,
        layers: vec![MemoryLayer {
            image: 1,
            right: SIZE.0 as f32,
            bottom: SIZE.1 as f32,
            place: Some(whole),
            surface: 1,
            changed: Some(whole),
            ..MemoryLayer::default()
        }],
        changed: None,
    })));
    let of_it = |body: &Body| match body {
        Body::WindowConfigure(now) => (now.window_id == 3).then_some(*now),
        _ => None,
    };
    until(&heard, "that the window is there", of_it);
    // It is read only into a window that is there.
    until(&heard, "that the picture was read", |body| match body {
        Body::MemoryFrameTaken(taken) => ((taken.display_id, taken.frame) == (3, 1)).then_some(()),
        _ => None,
    });

    let class: Vec<u16> = (WINDOW_NAMES.task_window_class.encode_utf16())
        .chain([0])
        .collect();
    // The program of the app's windows begins with the first one, and shows it once it has what is drawn for it.
    let end = Instant::now() + WAITS;
    let here: HWND = loop {
        // SAFETY: a name that ends with a zero.
        let here = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
        if !here.is_null() {
            break here;
        }
        assert!(Instant::now() < end, "no window is on the desktop");
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut at = windows_sys::Win32::Foundation::RECT::default();
    // SAFETY: a window of another program's, which stays as long as the guest's does, and a place for the answer.
    unsafe {
        assert_ne!(GetWindowRect(here, &mut at), 0);
        let (width, height) = (at.right - at.left + 80, at.bottom - at.top + 40);
        let how = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        assert_ne!(
            SetWindowPos(here, std::ptr::null_mut(), 0, 0, width, height, how),
            0
        );
    }
    let larger = (SIZE.0 as u32 + 80, SIZE.1 as u32 + 40);
    until(&heard, "the other size", |body| {
        of_it(body).filter(|now| (now.width, now.height) == larger)
    });
    says.say(window((larger.0 as i32, larger.1 as i32)));

    // The user closes it. The window stays until the guest says that it is gone.
    // SAFETY: as above.
    unsafe { PostMessageW(here, WM_CLOSE, 0, 0) };
    until(&heard, "that the user closes it", |body| match body {
        Body::CloseWindow(asked) => (asked.task_id == 3).then_some(()),
        _ => None,
    });
    // SAFETY: only a question.
    assert_ne!(unsafe { IsWindow(here) }, 0);
    assert!(says.say(Body::WindowRemoved(TaskRemoved { task_id: 3 })));
    // With the last window the kernel's process lets go of the window manager, which ends with all of its windows.
    // Its pipe is open as long as anybody here has an end of it.
    drop(says);
    leave.close();
    let ended = program.wait_for(Some(WAITS)).unwrap();
    assert_eq!(ended, Some(0));
    // The program that has the window closes it with the last word of the window manager, and may still be at it.
    let end = Instant::now() + WAITS;
    // SAFETY: as above.
    while unsafe { IsWindow(here) } != 0 {
        assert!(Instant::now() < end, "the window stays");
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(memory);
    let _ = std::fs::remove_dir_all(folder);
}
