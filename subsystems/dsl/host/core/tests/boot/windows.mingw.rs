//! The windows of a distribution's apps on the desktop of the user who runs the test.

use std::io::{BufRead, BufReader};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant, SystemTime};

use dsl_host_core::layout;
use dsl_host_core::windows::names::WINDOW_NAMES;
use dsx_window::compositor::window_marks::{read_time, task_windows_of, MarksChanged};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

use super::{program, shell, Shell, AS_ROOT, USER};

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

/// `time` as the journal's lines have it.
fn stamp(time: SystemTime) -> String {
    let since = time.duration_since(SystemTime::UNIX_EPOCH);
    dsx_base::resize_trace::utc_stamp(since.unwrap_or_default())
}

/// When the process that has the window `hwnd` started.
fn started(hwnd: isize) -> Option<SystemTime> {
    let (mut process, mut times) = (0, [FILETIME::default(); 4]);
    // SAFETY: writes the locals; the handle is this function's own, and closed with what has it.
    let read = unsafe {
        GetWindowThreadProcessId(hwnd as _, &mut process);
        let held = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if held.is_null() {
            return None;
        }
        let held = OwnedHandle::from_raw_handle(held);
        let [made, ended, kernel, user] = &mut times;
        GetProcessTimes(held.as_raw_handle(), made, ended, kernel, user)
    };
    // Windows counts tenths of a microsecond from 1601, which is so many seconds before 1970.
    const BEFORE: Duration = Duration::from_secs(11_644_473_600);
    let made = u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime);
    let since = Duration::from_nanos(made.checked_mul(100).filter(|_| read != 0)?);
    Some(SystemTime::UNIX_EPOCH + since.checked_sub(BEFORE)?)
}

fn window_manager() -> isize {
    let class: Vec<u16> = (WINDOW_NAMES.window_manager_class.encode_utf16())
        .chain([0])
        .collect();
    // SAFETY: a string that ends with a zero.
    unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) as isize }
}

/// Says what happened between an app's start and its window, on both sides and at which time, once the
/// window is there or the test gives up. The guest's clock is the host's.
struct Start<'a> {
    shell: &'a Shell,
    app: &'a str,
    asked: SystemTime,
    opened: Option<SystemTime>,
}

impl Drop for Start<'_> {
    fn drop(&mut self) {
        let now = SystemTime::now();
        let Start { app, asked, .. } = self;
        let took = now.duration_since(*asked).unwrap_or_default();
        println!("== {app}: {took:.1?} from asking for it until now");
        println!("   {} dsl-open was started", stamp(*asked));
        if let Some(opened) = self.opened {
            println!("   {} dsl-open said that it is open", stamp(opened));
        }
        let manager = Some(window_manager()).filter(|hwnd| *hwnd != 0);
        if let Some(at) = manager.and_then(started) {
            println!("   {} the window manager was started", stamp(at));
        }
        for (hwnd, _) in task_windows_of(&WINDOW_NAMES) {
            if let Some(at) = started(hwnd) {
                println!("   {} the program of a window was started", stamp(at));
            }
        }
        println!("   {} now", stamp(now));
        // The user's own systemd and what it starts write there too.
        let since = asked.duration_since(SystemTime::UNIX_EPOCH);
        let since = format!("--since=@{}", since.unwrap_or_default().as_secs());
        let words = [
            "journalctl",
            "--no-pager",
            "--utc",
            "--output=short-iso-precise",
        ];
        self.shell.run(&[&words[..], &[since.as_str()]].concat());
        if std::thread::panicking() {
            // Who waits, and in which of the kernel's calls.
            let columns = "pid,ppid,stat,wchan:32,args";
            self.shell.run(&["ps", "-e", "-o", columns]);
        }
    }
}

/// Closes the windows and waits until nothing of them runs on the host.
fn close(windows: &[isize]) {
    let (_, manager) = process_of(window_manager());
    let hosts: Vec<_> = windows.iter().map(|hwnd| process_of(*hwnd)).collect();
    for hwnd in windows {
        // SAFETY: takes no pointers.
        unsafe { PostMessageW(*hwnd as _, WM_CLOSE, 0, 0) };
    }
    for (_, host) in &hosts {
        ends(host, "the program of a window");
    }
    // Nothing of the windows runs while no app does.
    ends(&manager, "the window manager");
}

struct Log<'a>(&'a Shell);

impl Drop for Log<'_> {
    fn drop(&mut self) {
        let log = std::fs::read(layout::windows_log(&self.0.state)).unwrap_or_default();
        println!("== windows.log\n{}", String::from_utf8_lossy(&log));
    }
}

/// foot draws into shared memory of its own, and xterm through the X server that DSL brings: the distribution
/// has none.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr4_a_wayland_app_and_an_x11_app_each_open_one_window() {
    let shell = shell("windows");
    shell.has_a_user();
    let _log = Log(&shell);
    shell.say_faults();
    shell.update();
    let packages = ["foot", "xterm"];
    shell.must_as_root(&[&["apt-get", "install", "--yes"][..], &packages].concat());
    assert!(task_windows_of(&WINDOW_NAMES).is_empty());

    shell.has_no_x_server();

    let mut known: Vec<isize> = Vec::new();
    let mut hosts = Vec::new();
    for app in ["org.codeberg.dnkl.foot.desktop", "debian-xterm.desktop"] {
        if app.contains("xterm") {
            shell.has_dsls_x_server();
        }
        let mut start = Start {
            shell: &shell,
            app,
            asked: SystemTime::now(),
            opened: None,
        };
        open(&shell, app);
        let opened = SystemTime::now();
        start.opened = Some(opened);
        super::is_at_once(opened.duration_since(start.asked).unwrap_or_default());
        let windows = shown(known.len() + 1);
        drop(start);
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
        hosts.push(process_of(new).0);
        known = windows;
    }
    // Each app has a program of its own, so one that hangs takes no other's window with it.
    assert_ne!(hosts[0], hosts[1]);
    close(&known);
}

impl Shell {
    /// Begins `dsl shell <words> -- <command>`, whose input stays open.
    fn begin(&self, words: &[&str], command: &[&str]) -> Child {
        let shell = program(&self.programs, "dsl")
            .arg("--state")
            .arg(&self.state)
            .arg("shell")
            .args(words)
            .arg("--")
            .args(command)
            .stdin(Stdio::piped())
            .spawn();
        shell.unwrap()
    }

    /// Has a shell run the app `command`, whose one window opens and is closed, which ends the app.
    fn opens_a_window(&self, words: &[&str], command: &[&str]) {
        assert!(task_windows_of(&WINDOW_NAMES).is_empty());
        let begin = Instant::now();
        let mut app = self.begin(words, command);
        let windows = shown(1);
        let took = begin.elapsed();
        println!("== {words:?} {command:?}: a window after {took:.1?}");
        assert_eq!(app.try_wait().unwrap(), None, "{command:?} does not go on");
        close(&windows);
        app.wait().unwrap();
    }

    fn has_no_x_server(&self) {
        let server = self.run(&["sh", "-c", "command -v Xwayland"]);
        assert!(!server.status.success(), "the distribution has one already");
    }

    /// The server is built apart from the rest of the guest, and the other tests run without it.
    fn has_dsls_x_server(&self) {
        let server = self.programs.join("x-server").join("Xwayland");
        let place = server.display();
        assert!(server.is_file(), "there is no X server to test: {place}");
    }
}

/// The app is typed in a shell, by the default user, another one and root, while another shell stays open.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr4_l_fr6_an_app_that_a_shell_starts_opens_its_window() {
    let shell = shell("shell-windows");
    shell.has_a_user();
    let _log = Log(&shell);
    shell.say_faults();
    shell.update();
    let packages = ["foot", "dbus-user-session", "pulseaudio-utils"];
    shell.must_as_root(&[&["apt-get", "install", "--yes"][..], &packages].concat());
    shell.script_as_root("useradd --create-home --shell /bin/bash bob");
    shell.script("echo 'export DISPLAY=:77' > ~/.bash_profile");
    let home = ["--cd", "~"];
    let bob = ["-u", "bob", "--cd", "~"];
    let has = |command: &[&str]| shell.must(command).trim().to_owned();

    // Not one of them is there for a shell alone, and what is said of them leads somewhere.
    let uid = has(&["id", "-u"]);
    let bobs = shell.must_as(&bob, &["id", "-u"]).trim().to_owned();
    let services = [
        format!("dsl-compositor-{uid}.service"),
        format!("dsl-compositor-{bobs}.service"),
        format!("dsl-session-{uid}.service"),
        format!("user@{uid}.service"),
    ];
    let services: Vec<&str> = services.iter().map(String::as_str).collect();
    let open = shell.begin(&home, &["cat"]);
    assert_eq!(shell.states(&services), ["inactive"; 4]);
    let runtime = format!("/run/user/{uid}");
    assert_eq!(has(&["printenv", "XDG_RUNTIME_DIR"]), runtime);
    let owned = format!("700:{USER}");
    assert_eq!(has(&["stat", "-c", "%a:%U", &runtime]), owned);
    for name in ["WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"] {
        assert_ne!(has(&["printenv", name]), "", "{name}");
    }
    // The user's own profile has the last word.
    let login = has(&["bash", "--login", "-c", "printenv DISPLAY"]);
    assert_eq!(login, ":77");
    assert_eq!(shell.states(&services), ["inactive"; 4]);
    // The way to the host's window manager is the compositor's, and no program's of a user's.
    let device = "/dev/host-dsl-windows";
    let denied = shell.run(&["sh", "-c", &format!("exec 3<>{device}")]);
    assert!(!denied.status.success(), "a user opened {device}");

    for words in [&home[..], &bob, &AS_ROOT] {
        shell.opens_a_window(words, &["foot"]);
    }

    // Two users' at the same time, each with a compositor of their own.
    let mut apps = [&home[..], &bob].map(|words| shell.begin(words, &["foot"]));
    let windows = shown(2);
    assert_eq!(shell.states(&services[..2]), ["active"; 2]);
    close(&windows);
    for app in &mut apps {
        app.wait().unwrap();
    }

    // The sound server answers the user. This computer may have no speakers, and that is another matter
    // than a server that may not reach the host.
    shell.must(&["pactl", "info"]);
    shell.script(
        "head -c 96000 /dev/zero > quiet\n\
         timeout 20 pacat --raw --rate=48000 --channels=2 --format=s16le quiet || true",
    );
    let journal = shell.must_as_root(&["journalctl", "--no-pager", "--boot"]);
    let denied = |line: &&str| line.contains("dsl-") && line.contains("Permission denied");
    let denied: Vec<&str> = journal.lines().filter(denied).collect();
    assert!(denied.is_empty(), "{denied:#?}");

    // The first program that uses the user's D-Bus has the user's own systemd start, and reaches it.
    let ask = ["busctl", "--user", "status", "org.freedesktop.systemd1"];
    shell.must(&ask);
    // The compositors and the session went with their last programs. systemd keeps a user's own for ten seconds
    // after a login. One shell is still open.
    for service in &services {
        shell.wait_for_unit(service, "inactive");
    }
    // What was there before the login is there again.
    shell.must(&ask);
    drop(open);
}

/// xterm is typed in a shell. The distribution has no X server until the user installs one, which changes no
/// app.
#[test]
#[ignore = "needs DSL's kernel and a distribution's image"]
fn l_fr4_an_x11_app_opens_in_a_distribution_without_an_x_server() {
    let shell = shell("x11");
    shell.has_dsls_x_server();
    shell.has_a_user();
    let _log = Log(&shell);
    shell.say_faults();
    shell.update();
    shell.must(&["sudo", "apt-get", "install", "--yes", "xterm"]);
    shell.has_no_x_server();
    let home = ["--cd", "~"];
    shell.opens_a_window(&home, &["xterm"]);
    shell.opens_a_window(&AS_ROOT, &["xterm"]);
    shell.opens_a_window(&home, &["sudo", "xterm"]);
    shell.must(&["sudo", "apt-get", "install", "--yes", "xwayland"]);
    shell.opens_a_window(&home, &["xterm"]);
}
