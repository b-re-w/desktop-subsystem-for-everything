//! The questions, one after the other. Each window is one colour, which the picture is asked for.

use std::cell::Cell;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use dsw_guest_picture::{is_supported, Capture, Drawer};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, FILETIME, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetDC, GetPixel,
    InvalidateRect, ReleaseDC, UpdateWindow, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    SetWindowDisplayAffinity, SetWindowPos, ShowWindow, HWND_TOP, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_MINIMIZE, SW_RESTORE, WDA_EXCLUDEFROMCAPTURE,
    WDA_NONE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ERASEBKGND, WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};

// As Windows has them: red is the lowest byte.
const RED: u32 = 0x0020_20E0;
const GREEN: u32 = 0x0020_C020;
const BLUE: u32 = 0x00E0_4020;
const GREY: u32 = 0x0080_8080;
/// How long a picture may take before it counts as one that does not come.
const LONG: Duration = Duration::from_millis(1500);
const SHORT: Duration = Duration::from_millis(300);

thread_local! {
    /// The colour of what is drawn next, whichever window it is of.
    static COLOUR: Cell<u32> = const { Cell::new(GREY) };
}

unsafe extern "system" fn does(window: HWND, what: u32, one: WPARAM, other: LPARAM) -> LRESULT {
    // SAFETY: what Windows gave for a window of this thread's.
    unsafe {
        match what {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let into = BeginPaint(window, &mut paint);
                let brush = CreateSolidBrush(COLORREF(COLOUR.get()));
                FillRect(into, &paint.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(window, &paint);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, what, one, other),
        }
    }
}

struct Window(HWND);

impl Window {
    fn new(
        name: PCWSTR,
        (style, more): (WINDOW_STYLE, WINDOW_EX_STYLE),
        [left, top, width, height]: [i32; 4],
        owner: Option<HWND>,
        colour: u32,
    ) -> Result<Window> {
        COLOUR.set(colour);
        // SAFETY: the class is there, and the texts end with a zero.
        let window = unsafe {
            CreateWindowExW(
                more,
                w!("dsw-picture-probe"),
                name,
                style | WS_VISIBLE,
                left,
                top,
                width,
                height,
                owner,
                None,
                None,
                None,
            )?
        };
        let window = Window(window);
        window.draw(colour, None);
        Ok(window)
    }

    fn app(name: PCWSTR, at: [i32; 4], colour: u32) -> Result<Window> {
        let looks = (WS_OVERLAPPEDWINDOW, WS_EX_NOACTIVATE);
        Window::new(name, looks, at, None, colour)
    }

    fn draw(&self, colour: u32, part: Option<RECT>) {
        COLOUR.set(colour);
        // SAFETY: a window of this thread's, and a part or all of it.
        unsafe {
            let part = part.as_ref().map(|part| part as *const RECT);
            let _ = InvalidateRect(Some(self.0), part, false);
            let _ = UpdateWindow(self.0);
        }
        goes_on();
    }

    fn put(&self, at: (i32, i32), size: Option<(i32, i32)>) {
        let mut how = SWP_NOACTIVATE | SWP_NOZORDER;
        if size.is_none() {
            how |= SWP_NOSIZE;
        }
        let (width, height) = size.unwrap_or_default();
        // SAFETY: a window of this thread's.
        let _ = unsafe { SetWindowPos(self.0, None, at.0, at.1, width, height, how) };
        goes_on();
    }

    /// Where the user sees it.
    fn seen(&self) -> RECT {
        let mut at = RECT::default();
        let len = size_of::<RECT>() as u32;
        // SAFETY: room of the size said.
        let _ = unsafe {
            let into = (&raw mut at).cast();
            DwmGetWindowAttribute(self.0, DWMWA_EXTENDED_FRAME_BOUNDS, into, len)
        };
        at
    }

    fn size(&self) -> (i32, i32) {
        let seen = self.seen();
        (seen.right - seen.left, seen.bottom - seen.top)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: a window of this thread's.
        let _ = unsafe { DestroyWindow(self.0) };
        goes_on();
    }
}

/// Lets the windows of this thread do what they have to.
fn goes_on() {
    let mut message = MSG::default();
    // SAFETY: a place for a message of this thread's windows.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

type Point = [u8; 4];

/// What is kept of a picture.
#[derive(Debug, Clone, Default)]
struct Got {
    size: (i32, i32),
    middle: Point,
    corner: Point,
    /// The points in the middle of each side: left, top, right and bottom.
    sides: [Point; 4],
    /// How many points of the outermost four on each side are yellow as the frame that Windows shows is.
    yellow: usize,
    new: Vec<(i32, i32, i32, i32)>,
    /// How long it took to bring it to the processor.
    took: Duration,
}

struct Watched<'a> {
    drawer: &'a Drawer,
    capture: Capture,
    heard: Receiver<()>,
}

impl<'a> Watched<'a> {
    fn new(drawer: &'a Drawer, window: &Window) -> Result<Watched<'a>> {
        let (says, heard) = channel();
        let capture = Capture::begin(drawer, window.0, move || {
            let _ = says.send(());
        })?;
        Ok(Watched {
            drawer,
            capture,
            heard,
        })
    }

    /// The next picture, at most `long` later.
    fn next(&mut self, long: Duration) -> Option<Got> {
        let end = Instant::now() + long;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            goes_on();
            let step = left.min(Duration::from_millis(2));
            if self.heard.recv_timeout(step).is_err() {
                continue;
            }
            let mut got = Got::default();
            let began = Instant::now();
            let there = self.capture.take(self.drawer, |picture| {
                got.took = began.elapsed();
                let (width, height) = (picture.width as usize, picture.height as usize);
                let at = |x: usize, y: usize| -> Point {
                    let at = y.min(height - 1) * picture.pitch + x.min(width - 1) * 4;
                    std::array::from_fn(|one| picture.bytes[at + one])
                };
                got.size = (width as i32, height as i32);
                got.middle = at(width / 2, height / 2);
                got.corner = at(0, 0);
                got.sides = [
                    at(0, height / 2),
                    at(width / 2, 0),
                    at(width - 1, height / 2),
                    at(width / 2, height - 1),
                ];
                let mut look = |x, y| {
                    let [blue, green, red, _] = at(x, y);
                    let is_yellow = red > 180 && (120..=220).contains(&green) && blue < 90;
                    got.yellow += usize::from(is_yellow);
                };
                for deep in 0..4 {
                    for x in 0..width {
                        look(x, deep);
                        look(x, height.saturating_sub(1 + deep));
                    }
                    for y in 0..height {
                        look(deep, y);
                        look(width.saturating_sub(1 + deep), y);
                    }
                }
                let new = picture.new.iter();
                let new = new.map(|it| (it.left, it.top, it.right - it.left, it.bottom - it.top));
                got.new = new.collect();
            });
            if there.is_ok_and(|there| there) {
                return Some(got);
            }
        }
        None
    }

    /// The first picture whose middle is `colour`, and how long it took to come.
    fn until(&mut self, colour: u32, long: Duration) -> Option<(Got, Duration)> {
        let began = Instant::now();
        while let Some(left) = long.checked_sub(began.elapsed()) {
            let got = self.next(left)?;
            if is(got.middle, colour) {
                return Some((got, began.elapsed()));
            }
        }
        None
    }

    /// Takes what comes until nothing does.
    fn settle(&mut self) {
        while self.next(SHORT).is_some() {}
    }
}

/// Whether a point of a picture is the colour, which Windows has the other way round.
fn is([blue, green, red, _]: Point, colour: u32) -> bool {
    let [r, g, b, _] = colour.to_le_bytes();
    let all = [(red, r), (green, g), (blue, b)];
    all.iter().all(|(one, other)| one.abs_diff(*other) < 12)
}

fn say(what: &str, found: impl std::fmt::Display) {
    println!("{what}: {found}");
}

fn whether<T>(found: &Option<(T, Duration)>) -> String {
    match found {
        Some((_, long)) => format!("yes, after {:.1} ms", long.as_secs_f64() * 1e3),
        None => "no".to_owned(),
    }
}

fn shares(mut all: Vec<Duration>) -> String {
    all.sort();
    let at = |part: usize| all.get(all.len() * part / 100).copied().unwrap_or_default();
    let [half, most] = [50, 95].map(|part| at(part).as_secs_f64() * 1e3);
    let many = all.len();
    format!("{half:.2} ms for half of {many}, {most:.2} ms for 95 of 100")
}

/// How long the processor was busy for this program so far.
fn busy() -> Duration {
    let mut times = [FILETIME::default(); 4];
    let [made, ended, kernel, user] = &mut times;
    // SAFETY: this very process, and four places.
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), made, ended, kernel, user) };
    let long = |of: &FILETIME| (u64::from(of.dwHighDateTime) << 32) | u64::from(of.dwLowDateTime);
    Duration::from_nanos((long(kernel) + long(user)) * 100)
}

/// How much memory this program was promised, in KiB.
fn memory() -> usize {
    let mut all = PROCESS_MEMORY_COUNTERS::default();
    let len = size_of_val(&all) as u32;
    // SAFETY: room of the size said.
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut all, len) };
    all.PagefileUsage / 1024
}

/// The colour of the screen itself at a point.
fn on_screen(x: i32, y: i32) -> u32 {
    // SAFETY: the screen's own, given back at once.
    unsafe {
        let screen = GetDC(None);
        let colour = GetPixel(screen, x, y);
        ReleaseDC(None, screen);
        colour.0
    }
}

pub fn run() {
    if !is_supported() {
        println!("NOTHING WAS MEASURED: this Windows captures no windows");
        std::process::exit(3);
    }
    let code = match measure() {
        Ok(wrong) if wrong.is_empty() => {
            println!("the two that count are as they are to be");
            0
        }
        Ok(wrong) => {
            wrong.iter().for_each(|what| println!("WRONG: {what}"));
            1
        }
        Err(why) => {
            println!("WRONG: it broke off: {why}");
            1
        }
    };
    std::process::exit(code);
}

/// Measures all. What is not as the way that the windows of a guest are shown counts on.
fn measure() -> Result<Vec<&'static str>> {
    // SAFETY: nothing of this program was shown yet, and the class has a function of it.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(does),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: w!("dsw-picture-probe"),
            ..Default::default()
        });
    }
    let drawer = Drawer::new(std::env::args().any(|word| word == "--software"))?;
    say("what draws the pictures", drawer.name()?);
    let before = memory();
    let window = Window::app(w!("DSW picture probe"), [200, 200, 1000, 700], RED)?;
    let mut wrong = Vec::new();
    match frame_and_first(&drawer, &window, before)? {
        None => return Ok(vec!["no picture came, so nothing else was measured"]),
        Some(0) => {}
        Some(_) => wrong.push("the frame that Windows shows around the window is in its picture"),
    }
    let mut watched = Watched::new(&drawer, &window)?;
    watched.settle();
    costs(&window, &mut watched);
    if !places(&window, &mut watched)? {
        wrong.push("a change of a window that is covered does not come");
    }
    others(&drawer, &window, &mut watched)?;
    say(
        "memory at the end, in KiB more than before",
        memory().saturating_sub(before),
    );
    Ok(wrong)
}

/// The first picture, and how many points of a later one are as the frame that Windows shows. `None` without a picture.
fn frame_and_first(drawer: &Drawer, window: &Window, before: usize) -> Result<Option<usize>> {
    let seen = window.seen();
    let around = || {
        let middle = (seen.top + seen.bottom) / 2;
        let all = (-6..3).map(|far| format!("{:06x}", on_screen(seen.left + far, middle)));
        all.collect::<Vec<_>>().join(" ")
    };
    std::thread::sleep(SHORT);
    let without = around();
    let mut watched = Watched::new(drawer, window)?;
    say("it tells which parts are new", watched.capture.tells_new());
    let first = watched.until(RED, LONG);
    say("the first picture comes", whether(&first));
    let Some((first, _)) = first else {
        return Ok(None);
    };
    say(
        "its size, and that of the window as the user sees it",
        format!("{:?} {:?}", first.size, window.size()),
    );
    say(
        "its outermost corner (blue, green, red, how much it covers)",
        format!("{:?}", first.corner),
    );
    say("the middle of its sides", format!("{:?}", first.sides));
    std::thread::sleep(2 * SHORT);
    window.draw(GREEN, None);
    let second = watched.until(GREEN, LONG);
    let yellow = second.map(|(got, _)| got.yellow);
    say(
        "yellow points at its edges, as of the frame that Windows shows",
        format!("{yellow:?}"),
    );
    say(
        "the screen from 6 points left of the window on, before",
        without,
    );
    say("the same with a capture", around());
    say("memory for it, in KiB", memory().saturating_sub(before));
    Ok(yellow)
}

/// What it costs while nothing changes, and when all or little does.
fn costs(window: &Window, watched: &mut Watched<'_>) {
    let began = busy();
    let end = Instant::now() + Duration::from_secs(3);
    let mut idle = 0;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        idle += u32::from(watched.next(left).is_some());
    }
    say(
        "pictures in 3 s without a change, and the processor's time",
        format!("{idle}, {:?}", busy() - began),
    );
    let (mut waits, mut brings) = (Vec::new(), Vec::new());
    let (began, long) = (busy(), Instant::now());
    for turn in 0..60 {
        let colour = if turn % 2 == 0 { RED } else { BLUE };
        window.draw(colour, None);
        if let Some((got, wait)) = watched.until(colour, LONG) {
            waits.push(wait);
            brings.push(got.took);
        }
    }
    let (spent, long) = (busy() - began, long.elapsed());
    say("from a change of all to the picture", shares(waits));
    say("of that to bring it to the processor", shares(brings));
    say(
        "the processor's time for these, with drawing the window",
        format!("{spent:?} in {long:?}"),
    );
    let part = RECT {
        left: 100,
        top: 100,
        right: 120,
        bottom: 120,
    };
    window.draw(GREEN, Some(part));
    let got = watched.next(LONG).map(|got| (got.new, got.took));
    say(
        "new when 20 by 20 points change (left, top, width, height)",
        format!("{got:?}"),
    );
}

/// A window that is covered, on no screen, moved, and of another size. Whether the change of the covered one came.
fn places(window: &Window, watched: &mut Watched<'_>) -> Result<bool> {
    let cover = Window::app(w!("DSW picture probe, above"), [150, 150, 1200, 900], GREY)?;
    // SAFETY: a window of this thread's.
    let _ = unsafe {
        let how = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        SetWindowPos(cover.0, Some(HWND_TOP), 0, 0, 0, 0, how)
    };
    goes_on();
    std::thread::sleep(SHORT);
    window.draw(RED, None);
    let found = watched.until(RED, LONG);
    say("a change of one that is covered comes", whether(&found));
    let comes = found.is_some();
    drop(cover);

    window.put((-9000, 200), None);
    std::thread::sleep(SHORT);
    window.draw(BLUE, None);
    let found = watched.until(BLUE, LONG);
    say(
        "a change of one that is on no screen comes",
        whether(&found),
    );
    window.put((200, 200), None);
    watched.settle();
    let mut moved = 0;
    for step in 0..20 {
        window.put((200 + step * 5, 200), None);
        moved += u32::from(watched.next(Duration::from_millis(30)).is_some());
    }
    say(
        "pictures while it is moved 20 times and nothing else",
        moved,
    );
    window.put((200, 200), None);

    let mut late = Vec::new();
    for step in 1..=20 {
        let began = Instant::now();
        window.put((200, 200), Some((1000 - step * 15, 700 - step * 10)));
        window.draw(if step % 2 == 0 { RED } else { GREEN }, None);
        let wanted = window.size();
        while let Some(left) = (2 * SHORT).checked_sub(began.elapsed()) {
            match watched.next(left) {
                Some(got) if got.size == wanted => {
                    late.push(began.elapsed());
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
    }
    say(
        "of 20 new sizes, how late the picture had them",
        shares(late),
    );
    Ok(comes)
}

/// A menu of the window, one that asks not to be captured, and one that is minimized.
fn others(drawer: &Drawer, window: &Window, watched: &mut Watched<'_>) -> Result<()> {
    let seen = window.seen();
    let at = [seen.left - 60, seen.top + 100, 160, 200];
    let looks = (WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE);
    let menu = Window::new(w!("menu"), looks, at, Some(window.0), BLUE)?;
    window.draw(RED, None);
    let found = watched.until(RED, LONG);
    let found = found.map(|(got, _)| (got.size, is(got.sides[0], BLUE)));
    say(
        "with a menu partly outside, the size of the window's picture and whether the menu is in it",
        format!("{found:?}, of {:?}", window.size()),
    );
    let mut of_menu = Watched::new(drawer, &menu)?;
    let found = of_menu.until(BLUE, LONG);
    say("the menu has a picture of its own", whether(&found));
    drop((of_menu, menu));

    // SAFETY: a window of this thread's.
    let could = unsafe { SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE) }.is_ok();
    watched.settle();
    window.draw(GREEN, None);
    let found = watched.next(LONG).map(|got| got.middle);
    say(
        "one that asks not to be captured: whether it could, and the middle of its picture",
        format!("{could}, {found:?}"),
    );
    // SAFETY: as above.
    let _ = unsafe { SetWindowDisplayAffinity(window.0, WDA_NONE) };

    // SAFETY: as above.
    let _ = unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    watched.settle();
    window.draw(BLUE, None);
    let found = watched.until(BLUE, LONG);
    say("a change of one that is minimized comes", whether(&found));
    // SAFETY: as above.
    let _ = unsafe { ShowWindow(window.0, SW_RESTORE) };
    window.draw(GREEN, None);
    let found = watched.until(GREEN, LONG);
    say("the first picture once it is back", whether(&found));
    Ok(())
}
