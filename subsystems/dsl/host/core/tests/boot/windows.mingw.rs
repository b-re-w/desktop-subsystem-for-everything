//! The windows of a distribution's apps on the desktop of the user who runs the test.

use std::io::{BufRead, BufReader};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant, SystemTime};

use dsl_host_core::layout;
use dsl_host_core::windows::names::WINDOW_NAMES;
use dsx_window::compositor::occlusion::hidden_task_windows;
use dsx_window::compositor::window_marks::{read_time, task_windows_of, MarksChanged};
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::Foundation::{FILETIME, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetClientRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, WM_CLOSE,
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

/// Brings the window `hwnd` before all that are not kept before the others, and not to the keyboard.
/// It may come behind one that is kept there, so there is to be no other ([`put_back`]).
fn raise(hwnd: isize) {
    place(hwnd, HWND_TOPMOST);
}

/// Has the window `hwnd` be one like the others again, for the next one to come before it.
fn put_back(hwnd: isize) {
    place(hwnd, HWND_NOTOPMOST);
}

fn place(hwnd: isize, among: HWND) {
    let stays = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: a window of the desktop, and no pointers.
    let placed = unsafe { SetWindowPos(hwnd as _, among, 0, 0, 0, 0, stays) };
    let why = std::io::Error::last_os_error();
    assert_ne!(placed, 0, "the window {hwnd:#x} stays where it is: {why}");
}

/// Waits until the screen shows what the app of the window `hwnd` drew, which it does later than the
/// window has it: until then there is what lies behind. A window that others cover is never shown, so
/// it is raised first. Gives how long that took from when the window had it.
fn on_screen(hwnd: isize) -> Duration {
    let marks = MarksChanged::of(&WINDOW_NAMES).unwrap();
    let end = Instant::now() + SHOWN;
    raise(hwnd);
    loop {
        marks.arm();
        let [had, shown] = [
            WINDOW_NAMES.first_frame_property,
            WINDOW_NAMES.first_shown_property,
        ]
        .map(|property| read_time(hwnd, property));
        if let (Some(had), Some(shown)) = (had, shown) {
            return shown.saturating_sub(had);
        }
        if !marks.wait_until(end) {
            // Whether that is because of what lies before it.
            let task = (task_windows_of(&WINDOW_NAMES).into_iter())
                .find_map(|(window, task)| (window == hwnd).then_some(task));
            panic!(
                "the window of task {task:?} has a frame ({had:?}) and the screen does not show it. \
                 The tasks whose windows others cover are {:?}",
                hidden_task_windows(&WINDOW_NAMES)
            );
        }
    }
}

/// What the screen shows of a window's inside, a pixel after the other from the top left: blue,
/// green, red and one byte of nothing.
struct Picture {
    size: (i32, i32),
    pixels: Vec<[u8; 4]>,
}

impl Picture {
    /// Of the window `hwnd`, which is brought before the others and not to the keyboard.
    fn of(hwnd: isize) -> Picture {
        let (mut inside, mut corner) = (RECT::default(), POINT::default());
        // SAFETY: a window of the desktop and this function's own locals and objects, each let go
        // of below; the bits are read while their bitmap is there, and have the size asked for.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            raise(hwnd);
            // The desktop is drawn with it there.
            DwmFlush();
            assert_ne!(GetClientRect(hwnd as _, &mut inside), 0);
            assert_ne!(ClientToScreen(hwnd as _, &mut corner), 0);
            let size = (inside.right, inside.bottom);
            let screen = GetDC(std::ptr::null_mut());
            let memory = CreateCompatibleDC(screen);
            let mut about: BITMAPINFO = std::mem::zeroed();
            about.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            // From the top.
            (about.bmiHeader.biWidth, about.bmiHeader.biHeight) = (size.0, -size.1);
            (about.bmiHeader.biPlanes, about.bmiHeader.biBitCount) = (1, 32);
            let mut bits = std::ptr::null_mut();
            let none = std::ptr::null_mut();
            let bitmap = CreateDIBSection(memory, &about, DIB_RGB_COLORS, &mut bits, none, 0);
            assert!(!bitmap.is_null() && !bits.is_null());
            let before = SelectObject(memory, bitmap);
            let (x, y) = (corner.x, corner.y);
            assert_ne!(
                BitBlt(memory, 0, 0, size.0, size.1, screen, x, y, SRCCOPY),
                0
            );
            let count = (size.0 * size.1) as usize;
            let pixels = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), count).to_vec();
            SelectObject(memory, before);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(std::ptr::null_mut(), screen);
            Picture { size, pixels }
        }
    }

    /// The color at `x` from the left and `y` from the bottom: red, green and blue.
    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let row = self.size.1 - 1 - y;
        let [blue, green, red, _] = self.pixels[(row * self.size.0 + x) as usize];
        [red, green, blue]
    }

    /// How many pixels are of a red that nothing of a desktop has by itself.
    fn reds(&self) -> usize {
        let red = |[blue, green, red, _]: &&[u8; 4]| *red > 100 && *green < 60 && *blue < 60;
        self.pixels.iter().filter(red).count()
    }
}

/// The renderers of `folder` that run, each held.
fn renderers(folder: &std::path::Path) -> Vec<OwnedHandle> {
    let mut numbers = vec![0u32; 16384];
    let mut bytes = 0;
    let room = (numbers.len() * size_of::<u32>()) as u32;
    // SAFETY: room of the length given.
    assert_ne!(
        unsafe { K32EnumProcesses(numbers.as_mut_ptr(), room, &mut bytes) },
        0
    );
    numbers.truncate(bytes as usize / size_of::<u32>());
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let own = folder.canonicalize().unwrap().join("dsl-gfx.exe");
    let is_own = |process: &OwnedHandle| {
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        let handle = process.as_raw_handle();
        // SAFETY: an open handle, and room of the length given.
        let read = unsafe { QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut length) };
        let path = String::from_utf16_lossy(&path[..length as usize]);
        read != 0
            && std::path::Path::new(&path)
                .canonicalize()
                .is_ok_and(|path| path == own)
    };
    (numbers.into_iter())
        .filter_map(|number| {
            // SAFETY: no pointers; a handle that is not null is this function's own.
            let handle = unsafe { OpenProcess(access, 0, number) };
            (!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
        })
        .filter(is_own)
        .collect()
}

/// The cube of the Vulkan tools and the gears of Mesa's demos, each of Wayland and of X11. The
/// host's Vulkan is the computer's own: on one without a GPU, as CI's, the test needs a driver that
/// draws with the CPU, and says which it was. It has to share memory as a GPU's does, or the guest is
/// offered no device: Mesa's Dozen does, and its lavapipe on Windows does not. Mesa's OpenGL draws
/// with a Vulkan only where that has null descriptors, which every GPU's driver has and Dozen has not:
/// there the gears are drawn by the CPU, and the test says so.
#[test]
#[ignore = "needs DSL's kernel, a distribution's image, dsl-gfx and the guest's graphics driver"]
fn l_fr4_x_fr8_a_vulkan_app_and_opengl_apps_each_open_one_window_with_their_picture() {
    let shell = shell("gpu");
    shell.has_dsls_x_server();
    // The driver opens the renderer's devices as the user an app runs as.
    shell.has_a_user();
    let _log = Log(&shell);
    for file in ["dsl-gfx.exe", "graphics/libvulkan_dsl.so"] {
        assert!(shell.programs.join(file).is_file(), "there is no {file}");
    }
    shell.say_faults();
    shell.update();
    // Without what they recommend, which has drivers of Mesa's own that draw with the CPU in the
    // guest: a picture here is the host's.
    let packages = ["vulkan-tools", "mesa-utils", "foot", "fonts-dejavu-core"];
    let install = ["apt-get", "install", "--yes", "--no-install-recommends"];
    shell.must_as_root(&[&install[..], &packages].concat());
    shell.has_no_x_server();

    // An app that draws with the CPU calls no renderer.
    open(&shell, "org.codeberg.dnkl.foot.desktop");
    let foot = shown(1);
    assert_eq!(renderers(&shell.programs).len(), 0, "a renderer runs");
    let log = std::fs::read(layout::windows_log(&shell.state)).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    assert!(!log.contains("dsl-gfx"), "a renderer ran: {log}");

    // An app's driver opens the renderer, and the compositor's way to it is root's.
    shell.script("test -w /dev/host-graphics && test ! -r /dev/host-graphics-windows");
    shell.script_as_root("test -c /dev/host-graphics-windows");

    let about = shell.must(&["vulkaninfo", "--summary"]);
    println!("== the Vulkan of the guest\n{about}");
    assert!(about.contains("deviceName"), "no GPU: {about}");
    // Mesa draws OpenGL with a Vulkan of the CPU's only when it is asked to.
    let on_cpu = about.contains("PHYSICAL_DEVICE_TYPE_CPU");
    let asks = if on_cpu {
        "env MESA_LOADER_DRIVER_OVERRIDE=zink LIBGL_ALWAYS_SOFTWARE=1 "
    } else {
        ""
    };
    // One that opens no window. The X server ends with it, and the windows that are open stay.
    let nulls = shell.must(&["sh", "-c", "vulkaninfo | grep -w nullDescriptor || true"]);
    let on_vulkan = nulls.contains("true");
    println!("== OpenGL is to be drawn with the host's Vulkan: {on_vulkan}");
    for asked in [["glxinfo", "-B"], ["eglinfo", "-B"]] {
        let said = String::from_utf8_lossy(&shell.run(&asked).stdout).into_owned();
        if on_vulkan && !on_cpu {
            assert!(
                said.contains("zink"),
                "{asked:?} does not draw with it: {said}"
            );
        }
    }
    assert_eq!(shown(1), foot);

    let apps = [
        ("dsl-test-vulkan", "vkcube-wayland".to_owned()),
        ("dsl-test-vulkan-x11", "vkcube".to_owned()),
        ("dsl-test-gles", format!("{asks}es2gears_wayland")),
        ("dsl-test-glx", format!("{asks}glxgears")),
    ];
    for (name, command) in &apps {
        shell.script_as_root(&format!(
            "cat > /usr/share/applications/{name}.desktop <<'END'\n[Desktop Entry]\n\
             Type=Application\nName={name}\nExec={command}\nEND"
        ));
    }

    let mut known = foot.clone();
    for (name, _) in &apps {
        let app = format!("{name}.desktop");
        let start = Start {
            shell: &shell,
            app: &app,
            asked: SystemTime::now(),
            opened: None,
        };
        open(&shell, &app);
        let windows = shown(known.len() + 1);
        drop(start);
        let new = (windows.iter().copied())
            .find(|hwnd| !known.contains(hwnd))
            .unwrap();
        let took = on_screen(new);
        println!("{name}: on the screen {took:.1?} after the window had its first frame");
        let first = Picture::of(new);
        println!(
            "{name}: {:?}, {:?} at its corner",
            first.size,
            first.at(24, 24)
        );
        // The app draws on, so a picture that comes only with a later frame shows as that.
        for _ in 0..60 {
            // SAFETY: takes no pointers.
            unsafe { DwmFlush() };
        }
        let picture = Picture::of(new);
        let corner = picture.at(24, 24);
        println!("{name}: {corner:?} at its corner after 60 more of the desktop's frames");
        // An app of X11 opens its window before it draws in it, and one of Wayland by drawing.
        if !["dsl-test-vulkan-x11", "dsl-test-glx"].contains(name) {
            assert_eq!(
                first.at(24, 24),
                corner,
                "{name}'s first picture is another"
            );
        }
        if name.starts_with("dsl-test-vulkan") {
            // The cube is before a fifth of white.
            let is_it = corner.iter().all(|part| part.abs_diff(51) <= 3);
            assert!(is_it, "{name} shows {corner:?}");
        } else {
            // The gears are before black, and one of them is red.
            let reds = picture.reds();
            assert!(corner.iter().all(|part| *part <= 3), "{name}: {corner:?}");
            assert!(reds > 200, "{name} shows {reds} red pixels");
        }
        put_back(new);
        known = windows;
    }
    // One for all of them.
    let running = renderers(&shell.programs);
    assert_eq!(running.len(), 1, "{} renderers run", running.len());

    let (_, manager) = process_of(window_manager());
    // Demos do not listen to a window's close button.
    shell.script("pkill -f 'gears|vkcube'");
    // SAFETY: takes no pointers.
    unsafe { PostMessageW(foot[0] as _, WM_CLOSE, 0, 0) };
    ends(&running[0], "the renderer");
    ends(&manager, "the window manager");
}
