//! The windows of a distribution's apps on the desktop of the user who runs the test.

use std::io::{BufRead, BufReader};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Stdio;
use std::time::{Duration, Instant};

use dsl_host_core::layout;
use dsl_host_core::windows::names::WINDOW_NAMES;
use dsx_window::compositor::window_marks::{read_time, task_windows_of, MarksChanged};
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

use super::{program, shell, Shell};

/// How long an app may take to its first picture on a computer that does much else.
const SHOWN: Duration = Duration::from_secs(120);

/// The process that has the window `hwnd`, by its number, and held.
fn process_of(hwnd: isize) -> (u32, OwnedHandle) {
    let mut process = 0;
    // SAFETY: writes the local; the handle is this test's own.
    unsafe {
        GetWindowThreadProcessId(hwnd as _, &mut process);
        let held = OpenProcess(PROCESS_SYNCHRONIZE, 0, process);
        assert!(!held.is_null(), "no process has the window {hwnd:#x}");
        (process, OwnedHandle::from_raw_handle(held))
    }
}

fn ends(process: &OwnedHandle, what: &str) {
    // SAFETY: an open handle.
    let ended = unsafe { WaitForSingleObject(process.as_raw_handle(), 60_000) };
    assert_eq!(ended, WAIT_OBJECT_0, "{what} goes on");
}

/// Waits until `count` windows show what their apps drew, and gives them.
fn shown(count: usize) -> Vec<isize> {
    let marks = MarksChanged::of(&WINDOW_NAMES).unwrap();
    let end = Instant::now() + SHOWN;
    loop {
        marks.arm();
        let windows: Vec<isize> = (task_windows_of(&WINDOW_NAMES).into_iter())
            .map(|(hwnd, _)| hwnd)
            .collect();
        let drawn = (windows.iter())
            .filter(|hwnd| read_time(**hwnd, WINDOW_NAMES.first_frame_property).is_some())
            .count();
        assert!(windows.len() <= count, "{} windows opened", windows.len());
        if drawn == count {
            return windows;
        }
        if !marks.wait_until(end) {
            let marked = |property: &str| {
                let windows = task_windows_of(&WINDOW_NAMES);
                let times = windows.iter().map(|(hwnd, _)| read_time(*hwnd, property));
                format!("{:?}", times.collect::<Vec<_>>())
            };
            panic!(
                "nothing more was said of the windows: {drawn} of {count} apps had shown something. \
                 Now they say their first frames were at {}, and on the screen at {}",
                marked(WINDOW_NAMES.first_frame_property),
                marked(WINDOW_NAMES.first_shown_property)
            );
        }
    }
}

/// Opens `app` as its entry in the start menu does. `dsl-open` says why it cannot in a message that
/// stays until somebody has read it, and nobody does here: what it says goes to its errors first, so
/// the test ends with that.
fn open(shell: &Shell, app: &str) {
    let mut opener = program(&shell.programs, "dsl-open")
        .arg("--state")
        .arg(&shell.state)
        .args([&shell.id, app])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = String::new();
    let mut errors = BufReader::new(opener.stderr.take().unwrap());
    while errors.read_line(&mut said).unwrap() > 0 {
        if said.contains("dsl-open: ") {
            opener.kill().unwrap();
            break;
        }
    }
    let ended = opener.wait().unwrap();
    assert!(ended.success(), "{app} does not open: {said}");
}

struct Log<'a>(&'a Shell);

impl Drop for Log<'_> {
    fn drop(&mut self) {
        let log = std::fs::read(layout::windows_log(&self.0.state)).unwrap_or_default();
        println!("== windows.log\n{}", String::from_utf8_lossy(&log));
    }
}

/// foot draws into shared memory of its own, and xterm through the distribution's X server.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr4_a_wayland_app_and_an_x11_app_each_open_one_window() {
    let shell = shell("windows");
    let _log = Log(&shell);
    shell.say_faults();
    shell.update();
    let packages = ["foot", "xterm", "xwayland"];
    shell.must(&[&["apt-get", "install", "--yes"][..], &packages].concat());
    assert!(task_windows_of(&WINDOW_NAMES).is_empty());

    let mut known: Vec<isize> = Vec::new();
    let mut hosts = Vec::new();
    for app in ["org.codeberg.dnkl.foot.desktop", "debian-xterm.desktop"] {
        open(&shell, app);
        let windows = shown(known.len() + 1);
        if known.is_empty() {
            // The title bar was known before the window opened.
            let log = std::fs::read(layout::windows_log(&shell.state)).unwrap_or_default();
            let log = String::from_utf8_lossy(&log).into_owned();
            assert!(
                !log.contains("the app drew a frame of another size"),
                "{log}"
            );
        }
        let new = (windows.iter().copied())
            .find(|hwnd| !known.contains(hwnd))
            .unwrap();
        let mut title = [0; 64];
        // SAFETY: a window of the desktop, and room for the count the call is given.
        let length = unsafe {
            assert_ne!(IsWindowVisible(new as _), 0, "{app}");
            GetWindowTextW(new as _, title.as_mut_ptr(), title.len() as i32)
        };
        assert!(length > 0, "the window of {app} has no title");
        hosts.push((app, process_of(new)));
        known = windows;
    }
    // Each app has a program of its own, so one that hangs takes no other's window with it.
    assert_ne!(hosts[0].1 .0, hosts[1].1 .0);

    let class: Vec<u16> = (WINDOW_NAMES.window_manager_class.encode_utf16())
        .chain([0])
        .collect();
    // SAFETY: a string that ends with a zero.
    let manager = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) } as isize;
    let (_, manager) = process_of(manager);
    for hwnd in known {
        // SAFETY: takes no pointers.
        unsafe { PostMessageW(hwnd as _, WM_CLOSE, 0, 0) };
    }
    for (app, (_, host)) in &hosts {
        ends(host, app);
    }
    // Nothing of the windows runs while no app does.
    ends(&manager, "the window manager");
}
