//! Hears of the windows from Windows' own events, and says what is new. Nothing is looked at while nothing happens: while
//! there is no window to tell of, only a window that appears wakes it. What moves and what is called otherwise is heard
//! from the threads that have such windows alone, since every pointer and every caret tells of the same.
//!
//! It also does what the host says of the windows ([`crate::led`]): the host's desktop leads, and the windows here follow.
//! Only those of the programs that the host had opened are told of, and of whatever these started. All of them are in one
//! job, which has to be of this session: the first agent of a session makes it, and the service keeps it for the next.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::mpsc::{channel, Receiver, Sender};

use dsw_guest_windows::pipe::{hear, tell};
use dsw_guest_windows::placed::{is_drawn, places};
use dsw_guest_windows::scale;
use dsw_guest_windows::seen::{told_of, Handle, Kind, Look, Seen};
use dsw_guest_windows::typed::change;
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{GuestSays, MemoryFrame, WindowCall, WindowCursor};
use dsx_guest_windows::{decode, encode};
use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CAPTION_BUTTON_BOUNDS, DWMWA_CLOAKED,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
use windows_sys::Win32::System::JobObjects::{CreateJobObjectW, IsProcessInJob};
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, FindWindowExW, GetAncestor, GetClassNameW, GetDesktopWindow,
    GetForegroundWindow, GetMessageW, GetShellWindow, GetWindow, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, IsZoomed, PeekMessageW, PostThreadMessageW, EVENT_OBJECT_CLOAKED,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE,
    EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZESTART, GA_PARENT,
    GWL_EXSTYLE, GWL_STYLE, GW_OWNER, MSG, OBJID_CURSOR, OBJID_WINDOW, PM_NOREMOVE,
    WINDOWPLACEMENT, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP,
};

use crate::described::described;
use crate::led::{self, Led};
use crate::pictures::Pictures;
use crate::started;
use crate::text::Text;

/// The longest side of a picture that may be told of.
const MOST: i32 = dsx_guest_windows::checked::LONGEST_PICTURE as i32;
/// Says to this thread that there is something to look at, once for all that came until then.
const LOOK: u32 = WM_APP;
/// Says that the window that is named has a newer picture, that the host has read the last one of the window with the number
/// that is named, or that it wants all of it.
const NEWER: u32 = WM_APP + 1;
const READ: u32 = WM_APP + 2;
const WANTED: u32 = WM_APP + 3;
/// Says that the host said something of the windows, and that all is heard that it said at once.
const HEARD: u32 = WM_APP + 4;
const SETTLE: u32 = WM_APP + 5;
/// Says that there may be news of the text in an app.
const TYPED: u32 = WM_APP + 6;

/// Has the thread `to` come to what is said, with a window or a number.
fn post(to: u32, what: u32, of: usize) {
    // SAFETY: a message of numbers alone. One to a thread that is gone is an error, and as well.
    unsafe { PostThreadMessageW(to, what, of, 0) };
}

/// What the service says, which comes out of the pipe `from`. This program ends with that.
fn hear_the_host(mut from: impl Read, to: u32, says: &Sender<Body>) {
    while let Ok(Some(message)) = hear(&mut from) {
        match decode(&message) {
            Ok(Body::MemoryFrameTaken(taken)) => post(to, READ, taken.display_id as usize),
            Ok(Body::RequestFrame(asked)) => post(to, WANTED, asked.task_id as usize),
            Ok(body) => {
                // Whoever takes it is there as long as the program.
                let _ = says.send(body);
                post(to, HEARD, 0);
            }
            Err(_) => {}
        }
    }
    std::process::exit(0);
}

/// What is to be looked at, and which windows are told of. Nothing of it is held while Windows is asked for something, so
/// an event that comes then as well is taken.
#[derive(Default)]
struct Changed {
    all: Cell<bool>,
    some: RefCell<HashSet<Handle>>,
    is_said: Cell<bool>,
    told: RefCell<HashSet<Handle>>,
    /// The pointer looks otherwise, or the user began to drag these.
    pointer: Cell<bool>,
    dragged: RefCell<Vec<Handle>>,
}

impl Changed {
    /// Has this thread look, once for all that came until then. The wait for messages does not end for an event alone, and
    /// more of them may come at once.
    fn say(&self) {
        if !self.is_said.get() {
            // SAFETY: a message without anything to this very thread.
            let is_said = unsafe { PostThreadMessageW(GetCurrentThreadId(), LOOK, 0, 0) } != 0;
            self.is_said.set(is_said);
        }
    }
}

#[derive(Default)]
struct Agent {
    seen: Seen,
    /// What is heard of while there are windows, and what of the threads that have them.
    hooks: Vec<Hook>,
    of_threads: HashMap<u32, Hook>,
    /// The apps by their processes, for those that have windows.
    apps: HashMap<u32, String>,
    /// The programs that the host had opened. Without it no window is told of.
    ours: Option<OwnedHandle>,
    /// The apps that were described.
    described: HashSet<String>,
    /// How the pointer looked last, and over which window.
    pointer: Option<WindowCursor>,
}

thread_local! {
    static CHANGED: Changed = Changed::default();
}

/// Events that are heard of until this is dropped.
struct Hook(HWINEVENTHOOK);

impl Hook {
    /// Those from `first` to `last`, of one thread or of all (0).
    fn new(first: u32, last: u32, thread: u32) -> Option<Hook> {
        let how = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        // SAFETY: the function is this program's, and is called while this thread waits for its messages.
        let hook =
            unsafe { SetWinEventHook(first, last, null_mut(), Some(happened), 0, thread, how) };
        (!hook.is_null()).then_some(Hook(hook))
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: the hook is this one's, and of this thread.
        unsafe { UnhookWinEvent(self.0) };
    }
}

unsafe extern "system" fn happened(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_CURSOR {
        // That it is somewhere else is no news.
        if event != EVENT_OBJECT_LOCATIONCHANGE {
            CHANGED.with(|changed| {
                changed.pointer.set(true);
                changed.say();
            });
        }
        return;
    }
    if object != OBJID_WINDOW || child != 0 || window.is_null() {
        return;
    }
    CHANGED.with(|changed| {
        let handle = window as Handle;
        let is_told = changed.told.borrow().contains(&handle);
        let (all, one) = match event {
            // SAFETY: only questions about a window, which may be gone.
            EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED => unsafe {
                (GetAncestor(window, GA_PARENT) == GetDesktopWindow(), false)
            },
            // SAFETY: as above.
            EVENT_OBJECT_REORDER => unsafe { (window == GetDesktopWindow(), false) },
            EVENT_SYSTEM_FOREGROUND => (true, false),
            EVENT_SYSTEM_MOVESIZESTART => {
                if is_told {
                    changed.dragged.borrow_mut().push(handle);
                    changed.say();
                }
                (false, false)
            }
            EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED => (is_told, false),
            _ => (false, is_told),
        };
        if all {
            changed.all.set(true);
        }
        if one {
            changed.some.borrow_mut().insert(handle);
        }
        if all || one {
            changed.say();
        }
    });
}

unsafe extern "system" fn found(window: HWND, all: LPARAM) -> i32 {
    // SAFETY: the list that `visible` hands over, which waits for this.
    unsafe { &mut *(all as *mut Vec<HWND>) }.push(window);
    1
}

/// Whether the user can see it, were it not behind others.
fn is_visible(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: a window that may be gone, and room of the size said.
    unsafe {
        let len = size_of::<u32>() as u32;
        DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), len);
        IsWindowVisible(window) != 0 && cloaked == 0 && window != GetShellWindow()
    }
}

fn kind(window: HWND) -> Kind {
    // SAFETY: only questions about a window, which may be gone.
    let mut kind = unsafe {
        Kind {
            style: GetWindowLongPtrW(window, GWL_STYLE) as u32,
            more: GetWindowLongPtrW(window, GWL_EXSTYLE) as u32,
            owner: GetWindow(window, GW_OWNER) as Handle,
        }
    };
    kind.owner = led::owner(window, &kind);
    kind
}

/// The windows that are visible, from the front to the back.
fn visible() -> Vec<(Handle, Kind)> {
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the list is there until the call comes back, and nobody else has it.
    unsafe { EnumWindows(Some(found), (&raw mut all) as LPARAM) };
    all.retain(|window| is_visible(*window));
    let all = all.into_iter();
    all.map(|window| (window as Handle, kind(window))).collect()
}

fn thread_and_process(window: HWND) -> (u32, u32) {
    let mut process = 0;
    // SAFETY: a window that may be gone, and a place for the number.
    let thread = unsafe { GetWindowThreadProcessId(window, &mut process) };
    (thread, process)
}

/// What Windows calls the app of the process: by its package's name for it, or by its file.
fn app(process: u32) -> String {
    let mut text = [0u16; 1024];
    let mut len = text.len() as u32;
    // SAFETY: only a question may be asked with this handle.
    let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) };
    if opened.is_null() {
        return String::new();
    }
    // SAFETY: it was opened just now, and nobody else has it.
    let process = unsafe { OwnedHandle::from_raw_handle(opened) };
    let process = process.as_raw_handle();
    // SAFETY: there is as much room as said, and the length that was written comes back, with its zero.
    if unsafe { GetApplicationUserModelId(process, &mut len, text.as_mut_ptr()) } == 0 {
        return String::from_utf16_lossy(&text[..(len as usize).saturating_sub(1).min(text.len())]);
    }
    len = text.len() as u32;
    // SAFETY: as above, but for the zero.
    let done = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, text.as_mut_ptr(), &mut len)
    };
    match done {
        0 => String::new(),
        _ => String::from_utf16_lossy(&text[..(len as usize).min(text.len())]),
    }
}

/// The window whose program is the app. The frame of an app of the store is another program's, and the app's own window is
/// in it.
fn of_app(window: HWND) -> HWND {
    let mut name = [0u16; 64];
    // SAFETY: a window that may be gone, and as much room as said.
    let len = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    let name = String::from_utf16_lossy(&name[..usize::try_from(len).unwrap_or(0)]);
    if name != "ApplicationFrameWindow" {
        return window;
    }
    let inner: Vec<u16> = "Windows.UI.Core.CoreWindow\0".encode_utf16().collect();
    // SAFETY: the name ends with a zero, and the text is not asked for.
    let inner = unsafe { FindWindowExW(window, null_mut(), inner.as_ptr(), std::ptr::null()) };
    match inner.is_null() {
        true => window,
        false => inner,
    }
}

/// Where the window is, as the user sees it: without the edges that only take the pointer.
fn place(window: HWND, is_minimized: bool) -> [i32; 4] {
    // SAFETY: a window that may be gone, and room of the sizes said.
    unsafe {
        if is_minimized {
            let mut told = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            GetWindowPlacement(window, &mut told);
            let at = told.rcNormalPosition;
            // It is told from where the part of the monitor begins that is for windows.
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(MonitorFromRect(&at, MONITOR_DEFAULTTONEAREST), &mut monitor);
            let across = monitor.rcWork.left - monitor.rcMonitor.left;
            let down = monitor.rcWork.top - monitor.rcMonitor.top;
            return [
                at.left.saturating_add(across),
                at.top.saturating_add(down),
                at.right.saturating_add(across),
                at.bottom.saturating_add(down),
            ];
        }
    }
    places(window as Handle).map_or([0; 4], |(_, seen)| seen)
}

/// Where the buttons of its title bar are, where Windows draws them.
fn buttons(window: HWND) -> Option<[i32; 4]> {
    let (mut at, mut whole) = (RECT::default(), RECT::default());
    // SAFETY: a window that may be gone, and room of the sizes said.
    unsafe {
        let (what, len) = (DWMWA_CAPTION_BUTTON_BOUNDS as u32, size_of::<RECT>() as u32);
        if DwmGetWindowAttribute(window, what, (&raw mut at).cast(), len) != 0
            || GetWindowRect(window, &mut whole) == 0
        {
            return None;
        }
    }
    // They are told from the corner of the window with its edges.
    (at.right > at.left && at.bottom > at.top).then(|| {
        [
            whole.left + at.left,
            whole.top + at.top,
            whole.left + at.right,
            whole.top + at.bottom,
        ]
    })
}

impl Agent {
    /// Whether the window is of a program that the host had opened, or that such a one started.
    fn is_ours(&self, window: HWND) -> bool {
        let Some(job) = &self.ours else { return false };
        let (_, process) = thread_and_process(of_app(window));
        let mut is = 0;
        // SAFETY: only a question, about a process that may be gone, and a place for the answer.
        unsafe {
            let opened = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
            if opened.is_null() {
                return false;
            }
            let opened = OwnedHandle::from_raw_handle(opened);
            let (process, job): (HANDLE, HANDLE) = (opened.as_raw_handle(), job.as_raw_handle());
            IsProcessInJob(process, job, &mut is) != 0 && is != 0
        }
    }

    /// What is new of the text in the apps.
    fn of_text(&self, text: &Text) -> Vec<Body> {
        text.news(
            |window| self.seen.has(window),
            |window| {
                let id = self.seen.id(window)?;
                let [left, top, ..] = place(window as HWND, false);
                Some((id, (left, top)))
            },
        )
    }

    /// Says what the apps in `news` are called before anything else of them.
    fn describe(&mut self, news: Vec<Body>) -> Vec<Body> {
        let mut all = Vec::with_capacity(news.len());
        for body in news {
            if let Body::WindowUpdated(told) = &body {
                let app = told.window.as_ref().map(|window| &window.package_name);
                if let Some(app) = app.filter(|app| !self.described.contains(*app)) {
                    self.described.insert(app.clone());
                    all.extend(described(app));
                }
            }
            all.push(body);
        }
        all
    }

    /// What is new of the pointer, and what the user drags from here on.
    fn of_pointer(&mut self) -> Vec<Body> {
        let (is_new, dragged) =
            CHANGED.with(|changed| (changed.pointer.take(), changed.dragged.take()));
        let mut news = Vec::new();
        for handle in dragged {
            let id = self.seen.id(handle);
            if let Some((window_id, call)) = id.zip(led::dragged(handle as HWND)) {
                let call = Some(call);
                news.push(Body::WindowCall(WindowCall { window_id, call }));
            }
        }
        let now = is_new.then(led::pointer).flatten();
        let now = now.and_then(|(window, shape, image)| {
            Some(WindowCursor {
                window_id: self.seen.id(window as Handle)?,
                shape: shape as i32,
                image,
            })
        });
        if let Some(now) = now.filter(|now| self.pointer.as_ref() != Some(now)) {
            self.pointer = Some(now.clone());
            news.push(Body::WindowCursor(now));
        }
        news
    }

    fn look(&mut self, handle: Handle, kind: Kind) -> Look {
        let window = handle as HWND;
        let mut title = [0u16; 1024];
        // SAFETY: a window that may be gone, and as much room as said. The title of another program's window is asked of
        // Windows, not of the program.
        let len = unsafe { GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) };
        let title = &title[..usize::try_from(len).unwrap_or(0)];
        let (_, process) = thread_and_process(of_app(window));
        // SAFETY: only questions about it.
        let (is_minimized, is_maximized, dpi) = unsafe {
            (
                IsIconic(window) != 0,
                IsZoomed(window) != 0,
                // What the user sees has this scale, also of a program that knows of none: Windows draws that larger.
                GetDpiForSystem(),
            )
        };
        Look {
            kind,
            title: String::from_utf16_lossy(title),
            app: self
                .apps
                .entry(process)
                .or_insert_with(|| app(process))
                .clone(),
            process,
            dpi,
            at: place(window, is_minimized),
            buttons: buttons(window),
            is_minimized,
            is_maximized,
        }
    }

    /// Looks at what changed: at `some` of the windows, or at all without any. What is new of it.
    fn looks(&mut self, some: Option<HashSet<Handle>>) -> Vec<Body> {
        if let Some(some) = some {
            let mut news = Vec::new();
            for handle in some {
                let look = self.look(handle, kind(handle as HWND));
                news.extend(self.seen.one(handle, look));
            }
            return news;
        }
        let mut all = visible();
        all.retain(|(window, _)| self.is_ours(*window as HWND));
        let told = told_of(&all);
        // Before they are looked at, so that what changes from here on is looked at again.
        let handles = told.iter().map(|(handle, _)| *handle).collect();
        CHANGED.with(|changed| changed.told.replace(handles));
        let told = told.into_iter();
        let now: Vec<(Handle, Look)> = told
            .map(|(handle, kind)| (handle, self.look(handle, kind)))
            .collect();
        let has = |process: &u32| now.iter().any(|(_, look)| look.process == *process);
        self.apps.retain(|process, _| has(process));
        let threads = now.iter();
        let threads = threads.map(|(handle, _)| thread_and_process(*handle as HWND).0);
        let is_new = self.hear(threads.filter(|thread| *thread != 0).collect());
        // SAFETY: only a question.
        let front = unsafe { GetForegroundWindow() } as Handle;
        let news = self.seen.all(now, front);
        if is_new {
            // What happened before these were heard of is found by looking once more.
            CHANGED.with(|changed| changed.all.set(true));
        }
        news
    }

    /// The host is about to show the window of the number `id` by its part of the screen: where that is now, and then a
    /// picture of nothing, which says that the screen has the window there.
    fn is_at(&mut self, handle: Handle, id: i32) -> Vec<Body> {
        is_drawn();
        let mut news = self.looks(Some(HashSet::from([handle])));
        let [left, top, right, bottom] = place(handle as HWND, false);
        news.push(Body::MemoryFrame(MemoryFrame {
            display_id: id as u32,
            width: right.saturating_sub(left).clamp(1, MOST) as u32,
            height: bottom.saturating_sub(top).clamp(1, MOST) as u32,
            ..MemoryFrame::default()
        }));
        news
    }

    /// Hears of what there is to hear while `threads` have windows. Whether there is more of it than before.
    fn hear(&mut self, threads: HashSet<u32>) -> bool {
        let mut is_new = false;
        self.of_threads.retain(|thread, _| threads.contains(thread));
        for thread in &threads {
            if !self.of_threads.contains_key(thread) {
                let (first, last) = (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE);
                if let Some(hook) = Hook::new(first, last, *thread) {
                    self.of_threads.insert(*thread, hook);
                    is_new = true;
                }
            }
        }
        if threads.is_empty() {
            self.hooks.clear();
        } else if self.hooks.is_empty() {
            let all = [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
                (EVENT_OBJECT_HIDE, EVENT_OBJECT_REORDER),
                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CLOAKED),
                (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZESTART),
                // That of the pointer alone is taken of these.
                (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
            ];
            let hooks = all.into_iter();
            self.hooks = hooks
                .filter_map(|(first, last)| Hook::new(first, last, 0))
                .collect();
            is_new = true;
        }
        is_new
    }
}

/// The job of the programs that the host had opened. An agent that was here before made it, and then it is in the place of
/// what a program writes its errors to.
fn ours() -> std::io::Result<OwnedHandle> {
    // SAFETY: only a question, and a job without a name, a limit or anybody else who has it.
    let job = unsafe {
        let job = GetStdHandle(STD_ERROR_HANDLE);
        match job.is_null() || job == INVALID_HANDLE_VALUE {
            true => CreateJobObjectW(std::ptr::null(), std::ptr::null()),
            false => job,
        }
    };
    match job.is_null() {
        true => Err(std::io::Error::last_os_error()),
        // SAFETY: nobody else in this program uses it.
        false => Ok(unsafe { OwnedHandle::from_raw_handle(job) }),
    }
}

/// Has this thread look for news of the text.
fn typed() {
    // SAFETY: a question about this thread.
    post(unsafe { GetCurrentThreadId() }, TYPED, 0);
}

/// Does what the host said of the windows.
fn follow(said: &Receiver<Body>, agent: &Agent, led: &mut Led, text: &Text) {
    for body in said.try_iter() {
        match body {
            Body::WindowConfigure(now) => {
                if let Some(window) = agent.seen.handle(now.window_id) {
                    led.follow(window, now);
                }
            }
            Body::CloseWindow(asked) => {
                if let Some(window) = agent.seen.handle(asked.task_id) {
                    led::close(window);
                }
            }
            Body::Monitors(monitors) => led.monitors(monitors),
            body => {
                let change = change(&body);
                let change = change.and_then(|(id, change)| Some((agent.seen.handle(id)?, change)));
                if let Some((window, change)) = change {
                    text.put(window, change);
                }
            }
        }
    }
}

/// Tells the service of `news`. Without it there is nobody to tell, and then this is false.
fn say(into: &mut File, news: Vec<Body>) -> bool {
    news.into_iter()
        .all(|body| tell(into, &encode(body)).is_ok())
}

pub fn run() {
    // In the place of Windows' own desktop it only has to be there, until the user logs off.
    if std::env::args().nth(1).as_deref() == Some("shell") {
        loop {
            std::thread::park();
        }
    }
    // SAFETY: nothing of this program was shown yet. Places are the screen's own points from here on.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // The pipe to the service, in the place of what a program writes to.
    let output = std::io::stdout().as_raw_handle();
    if output.is_null() {
        return;
    }
    // SAFETY: nobody else in this program writes to it.
    let mut into = unsafe { File::from_raw_handle(output) };
    let mut message = MSG::default();
    // SAFETY: a place for a message. After this the thread has a row of them.
    unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE) };
    let appears = [EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED];
    let appears = appears.map(|event| Hook::new(event, event, 0));
    if appears.iter().any(Option::is_none) {
        // The service says that it ended.
        std::process::exit(1);
    }
    let ours = ours().ok();
    // A program is opened once that is done. Its first window is as large as the part of the screen for windows lets it be.
    if let Some(work) = started::words().and_then(|words| scale::said_work(&words)) {
        led::windows_fill(work);
    }
    // An app uses the input method that is the user's default as it begins, whichever that user chose there before.
    let (uses, steps) = dswtext::register::use_it(&started::languages());
    // The service takes it out of this process by its number, before anything else is said.
    let number = ours.as_ref().map_or(0, |job| job.as_raw_handle() as u64);
    if tell(&mut into, &number.to_le_bytes()).is_err() {
        return;
    }
    let mut agent = Agent {
        ours,
        ..Agent::default()
    };
    let mut led = Led::new();
    // The next start draws at the scale that the host has now. This one has the one of when its user logged on.
    if let Some(dpi) = started::words().and_then(|words| scale::said(&words)) {
        started::draw_at(started::whose(), dpi);
    }
    let text = Text::new(typed);
    // How it went is said in any case: only an app that takes text shows whether it is so.
    let what = match uses {
        true => "the host's input method is that of the apps",
        false => "the host's input method does not reach the apps",
    };
    // Each by itself, for the host takes none that is longer than a title.
    let steps = steps.into_iter().map(|step| format!("its input: {step}"));
    let all = std::iter::once(what.to_owned()).chain(steps);
    let all = all.map(|what| {
        let what = what.replace(char::is_control, " ");
        Body::GuestSays(GuestSays { what })
    });
    if !say(&mut into, all.collect()) {
        return;
    }
    let (says, said) = channel();
    // SAFETY: a question about this thread.
    let own = unsafe { GetCurrentThreadId() };
    let input = std::thread::Builder::new().stack_size(64 << 10);
    if input
        .spawn(move || hear_the_host(std::io::stdin(), own, &says))
        .is_err()
    {
        std::process::exit(1);
    }
    let mut pictures = Pictures::new(move |handle| post(own, NEWER, handle as usize));
    CHANGED.with(|changed| changed.all.set(true));
    loop {
        loop {
            let (all, some) = CHANGED.with(|changed| {
                changed.is_said.set(false);
                (changed.all.take(), changed.some.take())
            });
            let of_pointer = agent.of_pointer();
            if !say(&mut into, of_pointer) {
                return;
            }
            if !all && some.is_empty() {
                break;
            }
            let news = agent.looks((!all).then_some(some));
            let mut news = agent.describe(news);
            led.keep(|window| agent.seen.has(window));
            news.extend(pictures.of(agent.seen.with_pictures().collect()));
            // SAFETY: only a question.
            let front = unsafe { GetForegroundWindow() } as Handle;
            if all && agent.seen.has(front) {
                text.is_in(front);
            }
            news.extend(agent.of_text(&text));
            if !say(&mut into, news) {
                return;
            }
        }
        // SAFETY: a place for a message, which is only handed on.
        unsafe {
            loop {
                if GetMessageW(&mut message, null_mut(), 0, 0) <= 0 {
                    return;
                }
                let of = message.wParam;
                let news = match message.message {
                    _ if !message.hwnd.is_null() => {
                        DispatchMessageW(&message);
                        continue;
                    }
                    LOOK => break,
                    NEWER => pictures.newer(of as Handle),
                    READ => pictures.read(of as i32),
                    WANTED => match agent.seen.handle(of as i32) {
                        Some(handle) if !pictures.has(handle) => agent.is_at(handle, of as i32),
                        _ => pictures.wanted(of as i32),
                    },
                    HEARD => {
                        follow(&said, &agent, &mut led, &text);
                        if led.is_to_settle() {
                            post(own, SETTLE, 0);
                        }
                        continue;
                    }
                    TYPED => agent.of_text(&text),
                    SETTLE => {
                        led.settle();
                        continue;
                    }
                    _ => continue,
                };
                if !say(&mut into, news) {
                    return;
                }
                if pictures.is_to_begin() {
                    CHANGED.with(|changed| changed.all.set(true));
                    break;
                }
            }
        }
    }
}
