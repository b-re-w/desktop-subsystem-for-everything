//! DSL's window manager on Windows: the guests' windows as windows of the user's desktop.
//!
//! The service hands it each distribution's connection ([`super::handed`]). What a guest says of
//! its windows goes to the shared window manager ([`super::tasks`]), whose window programs have
//! the windows, and what the user does in them goes back. The apps' pixels are read where they
//! are ([`super::loans`], [`super::memory`]): they are copied once, into the window's texture. What
//! an app drew with the GPU a renderer copies there, on the GPU ([`super::renderers`]).
//!
//! One thread decides everything; the others wait for one thing each and tell it. The program
//! runs while a distribution has a window to show or may have one, and no longer.

use std::collections::{HashMap, HashSet};
use std::io::{self, Cursor, Read};
use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dsl_base_protocol::WINDOWS_LINK;
use dsx_base::background_process::{spawn, Background};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{
    clip_read::What, ClipKind, ClipOffer, ClipRead, DragStep, LentBufferTaken, MemoryFrameTaken,
    MemoryLoans, Monitors,
};
use dsx_hal::clipboard::{Clip, HostClipboard, MAX_CLIPBOARD_BYTES, MAX_IMAGE_BYTES};
use dsx_hal::clipboard_window::ClipboardWindow;
use dsx_process::link_listener::{connect, Carries, LinkListener};
use dsx_protocol::queue::{Bell, Bells};
use dsx_renderer::GraphicsStreamKind;
use dsx_transport::accept_wait::accept_until_stopped;
use dsx_transport::{FrameSender, Stop};
use dsx_window::app_windows::AppWindows;
use dsx_window::compositor::frames::FrameRouter;
use dsx_window::compositor::hosts::{
    monitors_changed, HostLauncher, HostsLooks, ManagerEventOf, ProgramIcon, RemoteWindow,
};
use dsx_window::compositor::log::use_log_names;
use dsx_window::compositor::manager_start::{
    start_manager, ManagerFrames, ManagerStart, StartedManager,
};
use dsx_window::compositor::memory_frames::MemoryFrame;
use dsx_window::compositor::resize_queue::{next_batch, DrawnFrames, ResizeQueue};
use dsx_window::compositor::window_hosts::PACKAGE_ARGUMENT;
use dsx_window::input::seat_keys::SeatInput;
use dsx_window::input::{InputEvent, PointerAction};
use dsx_window::scheduling;
use dsx_window::tasks::TaskRequest;
use dsx_window::window_monitors::{desktop_screens, monitors_may_have_changed, MonitorWindows};
use dsx_window::window_words::{PointerLook, WindowWord};
use windows_sys::Win32::Foundation::{POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowExW, GetCursorPos, GetMessageW, GetPropW, GetWindow,
    GetWindowThreadProcessId, PostThreadMessageW, RemovePropW, SetPropW, TranslateMessage,
    WindowFromPoint, GW_OWNER, MSG, WM_QUIT,
};

use super::clips::{self, Clips, Gives, HostRead};
use super::drag::{Drag, Place, Told};
use super::guests::{self, Guest, GuestEvent, Hears};
use super::handed::{taken, windows_open, Calls, Handed, Taken};
use super::input_link;
use super::loans::{Kernels, Loan, Loans};
use super::memory::{self, Frame, Pictures};
use super::names::{self, MANAGER_LOG, STATE_ARGUMENT, WINDOW_NAMES};
use super::renderers::{textures_on, Renderers};
use super::tasks::{self, App, Tasks, GUEST};
use crate::channels::{self, Caller};
use crate::looking::{Counted, Looking};

/// How long the frames are quiet before the window code calls them so. Nothing here waits for it.
const QUIET: Duration = Duration::from_secs(5);

/// The key that gives a drag up, as evdev numbers it.
const ESCAPE: u32 = 1;

/// The names of text and of a picture, as the apps know them, the best first.
const TEXTS: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
const PICTURE: &str = "image/png";

/// What the user's clipboard holds that a guest can paste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    Text,
    Picture,
}

fn holds(clip: &Clip) -> Holds {
    match clip {
        Clip::Text(_) => Holds::Text,
        Clip::Image(_) => Holds::Picture,
    }
}

enum Event {
    /// The service handed a connection over, or will hand none over any more.
    Handed,
    /// An app that draws with the GPU connected, or its kernel for it; and one may be gone.
    Graphics(GraphicsStreamKind, OwnedHandle, String),
    GraphicsEnded,
    ServiceGone,
    /// The first window of a kernel's distributions opened, or the last one is gone.
    Open(String, bool),
    Guest(GuestEvent),
    Lent(u32, Loan),
    /// The window manager's list of windows changed.
    Listed,
    Requests(Vec<TaskRequest>),
    Input(InputEvent),
    Monitors(Monitors),
    /// The user copied something, or what a guest held is gone and this is there again.
    Copied(Option<Holds>),
    Drawn {
        display: u32,
        frame: u64,
        shown: bool,
    },
}

/// The way to the thread that decides.
#[derive(Clone)]
struct Door(mpsc::Sender<Event>);

impl Door {
    fn tell(&self, event: Event) {
        // Nobody hears it once the program ends.
        let _ = self.0.send(event);
    }
}

/// The way of the guests' threads in, which share it.
struct Ear(Mutex<Door>);

impl Hears for Ear {
    fn hear(&self, event: GuestEvent) {
        let door = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        door.tell(Event::Guest(event));
    }
}

/// Starts each app's window program.
struct Launcher {
    program: PathBuf,
    state: PathBuf,
}

impl HostLauncher<App> for Launcher {
    fn start(&mut self, package: &str, _app: Option<&App>) -> Result<(), String> {
        let mut start = Background::new(&self.program);
        start.args = vec![
            STATE_ARGUMENT.to_owned(),
            self.state.to_string_lossy().into_owned(),
            PACKAGE_ARGUMENT.to_owned(),
            package.to_owned(),
        ];
        spawn(&start)
            .map(drop)
            .map_err(|why| format!("{}: {why}", self.program.display()))
    }

    fn start_showing(&mut self, package: &str, app: Option<&App>) -> Result<ProgramIcon, String> {
        // The program is the same for every app: it is told the app's name and icon.
        self.start(package, app).map(|()| ProgramIcon::Older)
    }

    // The program's file is every app's, so nothing waits for its end.
    fn ended(&mut self, _package: &str, _app: Option<&App>) {}
    fn exited(&mut self, _package: &str) {}
}

/// One distribution's compositor.
struct Peer {
    guest: Guest,
    pictures: Pictures<Loan>,
    _loans: Option<Loans>,
}

/// The thread that draws one window's frames, which waits for the window's own program: another
/// app's window waits for none of it.
type Drawer = mpsc::Sender<(Frame<Loan>, u32)>;

struct Manager {
    door: Door,
    link: String,
    kernels: Arc<Kernels>,
    events: mpsc::Sender<ManagerEventOf<App>>,
    router: Arc<FrameRouter<RemoteWindow>>,
    listing: Arc<Mutex<Vec<i32>>>,
    tasks: Tasks,
    peers: HashMap<u32, Peer>,
    drawers: HashMap<u32, Drawer>,
    renderers: Renderers,
    clips: Clips,
    gives: Gives,
    clipboard: Option<ClipboardWindow>,
    /// Counts what was copied, so that a clip that is still on its way does not replace a newer.
    copied: Arc<AtomicU32>,
    drag: Option<Drag>,
    /// The window a button is down in, and how each window's pointer looks.
    pressed: Option<i32>,
    looks: HashMap<i32, PointerLook>,
    /// The windows whose program is noted ([`set_program`]).
    programs: HashSet<i32>,
    /// The connections that were handed over and have not said who they are.
    waiting: usize,
    /// One was handed over since the start.
    came: bool,
    service_gone: bool,
    /// The way to the service, which is told whether a window is open.
    service: Box<dyn FrameSender>,
}

/// Runs the window manager of the state `state`, whose service hands connections over at `from`,
/// until nothing is left to show.
pub fn run(state: &Path, from: &str) -> Result<(), String> {
    use_log_names(&MANAGER_LOG);
    if let Err(why) = scheduling::raise_this_process() {
        eprintln!("dsl-wm: {why}");
    }
    // Places on the desktop are its pixels.
    // SAFETY: takes no pointers, and is this thread's own.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let hosts = channels::bind(&names::hosts(state), Carries::Frames, Caller::User)?;
    let input = channels::bind(&names::input(state), Carries::Frames, Caller::User)?;
    let program = std::env::current_exe().map_err(|why| why.to_string())?;
    // Last of what may fail: from here on the service counts on this program.
    let mut service = connect(from).map_err(|why| format!("the service is not there: {why}"))?;
    let leave = (service.closer()).map_err(|why| format!("the service cannot be left: {why}"))?;
    let to_service = (service.try_clone_sender()).ok_or("the service cannot be told anything")?;

    let (to, events) = mpsc::channel();
    let door = Door(to);
    let stop = Stop::new();
    let kernels = Arc::<Kernels>::default();
    let listing = Arc::<Mutex<Vec<i32>>>::default();
    let listed = Arc::<Bells>::default();
    let bell = Bell::new();
    listed.add(bell.clone());
    let drawn = DrawnFrames::default();
    let StartedManager {
        events: to_windows,
        requests,
        router,
        threads: windows,
        ..
    } = start_manager::<App>(ManagerStart {
        frames: Some(ManagerFrames {
            // The renderers come and go with the apps that draw with the GPU, and have a way to the
            // windows of their own.
            present: Arc::new(|_| Ok(())),
            luid: Arc::new(textures_on),
            forget: Box::new(|_| {}),
            generation: Box::new(|| 0),
            on_device_change: Box::new(|_| {}),
        }),
        lazy_devices: true,
        quiet: QUIET,
        launcher: Box::new(Launcher {
            program: program.with_file_name(names::APP_WINDOW),
            state: state.to_owned(),
        }),
        listener: Box::new(hosts),
        stop: stop.clone(),
        logger: None,
        listing: Arc::clone(&listing),
        listed,
        gpu_resets_seen: Arc::default(),
        sized: None,
        shown: Box::new(|_| {}),
        looks: HostsLooks {
            build: "dsl-wm",
            names: &WINDOW_NAMES,
            model: &GUEST.display,
        },
        names: &WINDOW_NAMES,
        places: None,
        open_app_page: |_| Err("DSL has no page for an app".to_owned()),
        trim_wake: Arc::default(),
        fronts: None,
        media_pressed: None,
        recover: None,
        drawn: drawn.clone(),
    });

    let mut manager = Manager {
        door: door.clone(),
        link: channels::link(state, WINDOWS_LINK),
        kernels: Arc::clone(&kernels),
        events: to_windows,
        renderers: Renderers::new(state, &router, {
            let door = Mutex::new(door.clone());
            Arc::new(move || {
                let door = door.lock().unwrap_or_else(PoisonError::into_inner);
                door.tell(Event::GraphicsEnded);
            })
        }),
        router,
        listing,
        tasks: Tasks::default(),
        peers: HashMap::new(),
        drawers: HashMap::new(),
        clips: Clips::default(),
        gives: Gives::default(),
        clipboard: None,
        copied: Arc::default(),
        drag: None,
        pressed: None,
        looks: HashMap::new(),
        programs: HashSet::new(),
        waiting: 0,
        came: false,
        service_gone: false,
        service: to_service,
    };
    // There is no guest yet, and no settings of the windows but the window manager's own.
    manager.tell_windows(ManagerEventOf::<App>::Sync(Vec::new()));
    manager.tell_windows(ManagerEventOf::<App>::AppWindows(AppWindows::default()));
    // It says how high its title bar is with this, before any window opens. A first window would open
    // without the title bar otherwise, and change its size twice once the app has drawn.
    manager.tell_windows(ManagerEventOf::<App>::MonitorsChanged);

    let mut threads = Threads(windows);
    threads.start("dsl-wm-listed", {
        let (door, stop) = (door.clone(), stop.clone());
        move || {
            let _ends = stop.close_on_stop(bell.closer());
            let mut seen = 0;
            while bell.wait(&mut seen) {
                door.tell(Event::Listed);
            }
        }
    })?;
    threads.start("dsl-wm-requests", {
        let door = door.clone();
        move || {
            let mut queue = ResizeQueue::new(drawn).woken_through(&requests);
            while let Some(incoming) = next_batch(&requests, queue.patience_left(Instant::now())) {
                let go = queue.step(incoming, Instant::now());
                if !go.is_empty() {
                    door.tell(Event::Requests(go));
                }
            }
        }
    })?;
    threads.start("dsl-wm-input", {
        let (door, stop) = (door.clone(), stop.clone());
        move || serve_input(input, &stop, &door)
    })?;
    let desktop = Desktop::follow(&door, &mut threads)?;
    manager.follow_clipboard();

    let (hand, handed) = dsx_protocol::queue::channel();
    threads.start("dsl-wm-guests", {
        let (door, stop) = (door.clone(), stop.clone());
        move || {
            let opens = Mutex::new(door.clone());
            let looking = Looking::telling(move |kernel, open| {
                let door = opens.lock().unwrap_or_else(PoisonError::into_inner);
                door.tell(Event::Open(kernel.to_owned(), open));
            });
            let hears: Arc<dyn Hears> = Arc::new(Counted {
                looking: Arc::new(looking),
                shows: Ear(Mutex::new(door)),
            });
            guests::serve(&mut Handed::new(handed), &stop, &hears);
        }
    })?;
    threads.start("dsl-wm-service", move || {
        while let Ok(frame) = service.recv(None) {
            // SAFETY: the service made the handles in this process for this alone.
            let Some(Taken {
                what,
                pipe,
                process,
                kernel,
            }) = (unsafe { taken(&frame) })
            else {
                eprintln!("dsl-wm: the service handed over no connection");
                continue;
            };
            match what {
                Calls::Windows => {
                    kernels.add(process);
                    door.tell(Event::Handed);
                    let _ = hand.send(pipe);
                }
                Calls::Graphics(kind) => door.tell(Event::Graphics(kind, pipe, kernel)),
            }
        }
        door.tell(Event::ServiceGone);
    })?;

    while !manager.is_done() {
        match events.recv() {
            Ok(event) => manager.hear(event),
            Err(_) => break,
        }
    }
    // Before anything else: the service starts another for a connection that comes from here on.
    leave.close();
    stop.stop();
    drop(desktop);
    drop(manager);
    for thread in threads.0 {
        let _ = thread.join();
    }
    Ok(())
}

/// The threads this program waits for at its end.
struct Threads(Vec<JoinHandle<()>>);

impl Threads {
    fn start(&mut self, name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), String> {
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(work)
            .map_err(|why| format!("{name}: {why}"))?;
        self.0.push(thread);
        Ok(())
    }
}

/// Runs `work` on a thread nobody waits for. False, and said, when there is no more room for one.
fn aside(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
    let started = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work);
    if let Err(why) = &started {
        eprintln!("dsl-wm: {name}: {why}");
    }
    started.is_ok()
}

/// Takes what the user does in the windows from the apps' window programs.
fn serve_input(mut listener: LinkListener, stop: &Stop, door: &Door) {
    let ended = accept_until_stopped(
        &mut listener,
        stop,
        |why| eprintln!("dsl-wm: a window's input does not come: {why}"),
        |mut connection, hold| {
            let (door, stop) = (door.clone(), stop.clone());
            aside("dsl-wm-input", move || {
                let _hold = hold;
                let Ok(closer) = connection.closer() else {
                    return;
                };
                let _closing = stop.close_on_stop(closer);
                scheduling::raise_this_thread();
                while let Ok(frame) = connection.recv(None) {
                    match input_link::decode(&frame) {
                        Ok(event) => door.tell(Event::Input(event)),
                        Err(why) => eprintln!("dsl-wm: a window's input is not clear: {why}"),
                    }
                }
            });
        },
    );
    if let Err(why) = ended {
        eprintln!("dsl-wm: no more input is taken: {why}");
    }
}

thread_local! {
    /// The way of the hidden windows' thread in.
    static HEARING: std::cell::RefCell<Option<Door>> = const { std::cell::RefCell::new(None) };
}

fn say_monitors() {
    HEARING.with(|door| {
        if let Some(door) = &*door.borrow() {
            // The guests place their menus: this host says where every window is.
            let told = tasks::told_monitors(&desktop_screens(), false);
            door.tell(Event::Monitors(told));
        }
    });
}

fn heard(message: u32, wparam: WPARAM) {
    if monitors_may_have_changed(message, wparam) {
        monitors_changed();
        say_monitors();
    }
}

/// The hidden windows that hear of the monitors. Another program finds this one by them, to pass
/// it the right to bring a window to the front.
struct Desktop(u32);

impl Desktop {
    fn follow(door: &Door, threads: &mut Threads) -> Result<Desktop, String> {
        let door = door.clone();
        let (ready, is_ready) = mpsc::channel();
        threads.start("dsl-wm-desktop", move || {
            HEARING.with(|hearing| *hearing.borrow_mut() = Some(door));
            let mut windows = MonitorWindows::open(WINDOW_NAMES.window_manager_class, heard);
            // As they are now: a change before the windows were there was heard by none.
            say_monitors();
            // The windows made this thread's queue, which a message to the thread needs.
            // SAFETY: takes nothing.
            let _ = ready.send((unsafe { GetCurrentThreadId() }, windows.is_some()));
            if windows.is_none() {
                return;
            }
            // SAFETY: plain data, for which zero is the start.
            let mut message: MSG = unsafe { std::mem::zeroed() };
            // SAFETY: this thread's own messages, into the local.
            while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
                // SAFETY: a message that just came.
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                if let Some(windows) = &mut windows {
                    windows.follow_monitors();
                }
            }
        })?;
        match is_ready.recv() {
            Ok((thread, true)) => Ok(Desktop(thread)),
            _ => Err("no window hears of the monitors".to_owned()),
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: takes no pointers. The thread has a queue, as it has windows.
        unsafe { PostThreadMessageW(self.0, WM_QUIT, 0, 0) };
    }
}

/// Notes which program the window `number` is of ([`names::program_property`]), or that it is gone.
fn set_program(number: i32, mark: Option<isize>) {
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let class = wide(WINDOW_NAMES.window_manager_class);
    let property = wide(&names::program_property(number));
    let mut window = std::ptr::null_mut();
    loop {
        let mut process = 0;
        // SAFETY: the names live through the calls, which write the local at the most. A window that is gone
        // fails them.
        unsafe {
            window = FindWindowExW(
                std::ptr::null_mut(),
                window,
                class.as_ptr(),
                std::ptr::null(),
            );
            if window.is_null() {
                return;
            }
            GetWindowThreadProcessId(window, &mut process);
            if process != std::process::id() {
                continue;
            }
            match mark {
                Some(mark) => {
                    SetPropW(window, property.as_ptr(), mark as *mut _);
                }
                None => {
                    RemovePropW(window, property.as_ptr());
                }
            }
        }
        return;
    }
}

/// The window of a guest's app under the pointer, and the place in it.
fn under_pointer() -> Option<(i32, (i32, i32))> {
    let property: Vec<u16> = (WINDOW_NAMES.task_property.encode_utf16())
        .chain(std::iter::once(0))
        .collect();
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: writes the local, and asks about windows that may be gone meanwhile, which fails.
    unsafe {
        if GetCursorPos(&mut at) == 0 {
            return None;
        }
        let mut window = WindowFromPoint(at);
        // A window that carries no number stands for the one it belongs to.
        while !window.is_null() {
            let number = GetPropW(window, property.as_ptr()) as isize;
            if number > 0 {
                let known = ScreenToClient(window, &mut at) != 0;
                return known.then_some(((number - 1) as i32, (at.x, at.y)));
            }
            window = GetWindow(window, GW_OWNER);
        }
    }
    None
}

/// Draws the frames of `display` until its window is gone.
fn draw(
    display: u32,
    frames: mpsc::Receiver<(Frame<Loan>, u32)>,
    router: &FrameRouter<RemoteWindow>,
    door: &Door,
) {
    scheduling::raise_this_thread();
    for (frame, band) in frames {
        let layers = frame.layers(band);
        let (width, height) = frame.size;
        let whole = MemoryFrame {
            size: (width, height.saturating_add(band)),
            background: 0,
            layers: &layers,
            changed: frame.changed(band),
        };
        // SAFETY: the pages of every layer stay readable while `frame` is there.
        let shown = unsafe { router.draw(display, &whole) };
        let number = frame.number;
        // The app may have its buffers back from here on.
        drop(layers);
        drop(frame);
        door.tell(Event::Drawn {
            display,
            frame: number,
            shown,
        });
    }
}

/// The user's clipboard as the format `name`, read when a guest pastes it.
fn from_clipboard(clip: Option<Clip>, name: &str) -> io::Result<Box<dyn Read + Send>> {
    match clip {
        Some(Clip::Text(text)) if TEXTS.contains(&name) => Ok(Box::new(Cursor::new(
            text.replace("\r\n", "\n").into_bytes(),
        ))),
        Some(Clip::Image(png)) if name == PICTURE => Ok(Box::new(Cursor::new(png))),
        _ => Err(io::Error::other("something else was copied since")),
    }
}

/// What a guest's app copied, as the user's clipboard takes it.
fn for_clipboard(what: Holds, content: impl Read) -> Result<Clip, String> {
    let most = match what {
        Holds::Text => MAX_CLIPBOARD_BYTES,
        Holds::Picture => MAX_IMAGE_BYTES,
    };
    let mut bytes = Vec::new();
    // One byte more than may cross, which says that it is too long.
    (content.take(most as u64 + 1).read_to_end(&mut bytes)).map_err(|why| why.to_string())?;
    let clip = match what {
        Holds::Text if bytes.len() > most => return Err("the text is too long".to_owned()),
        Holds::Text => {
            let text = String::from_utf8(bytes).map_err(|_| "it is no text")?;
            // Some apps end a copied text with a zero.
            let text = text.trim_end_matches('\0').replace("\r\n", "\n");
            Clip::Text(text.replace('\n', "\r\n"))
        }
        Holds::Picture => Clip::Image(bytes.into()),
    };
    clip.check("distribution").map(|()| clip)
}

/// Which of the formats an app offers goes to the user's clipboard.
fn best_of(offered: &[String]) -> Option<(Holds, &'static str)> {
    let is_there = |name: &&str| offered.iter().any(|offered| offered == name);
    let text = TEXTS.into_iter().find(is_there);
    text.map(|name| (Holds::Text, name))
        .or_else(|| is_there(&PICTURE).then_some((Holds::Picture, PICTURE)))
}

impl Manager {
    /// Whether nothing is left to show, and nothing may come.
    fn is_done(&self) -> bool {
        let ended = self.peers.is_empty() && self.waiting == 0;
        let used = !self.shown().is_empty() || self.renderers.are_used();
        ended && (self.came || self.service_gone) && !used
    }

    /// The windows that are open.
    fn shown(&self) -> Vec<i32> {
        let listing = self.listing.lock();
        listing.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn tell_windows(&self, event: ManagerEventOf<App>) {
        // It ends only with this program.
        let _ = self.events.send(event);
    }

    fn follow_clipboard(&mut self) {
        match ClipboardWindow::open("DslClipboard", "dsl-wm-clipboard") {
            Ok((window, changes)) => {
                self.clipboard = Some(window);
                let door = self.door.clone();
                aside("dsl-wm-copied", move || {
                    // Only what it is: a guest that pastes it has it read again.
                    while let Ok(clip) = changes.recv() {
                        door.tell(Event::Copied(Some(holds(&clip))));
                    }
                });
                self.look_at_clipboard();
            }
            Err(why) => eprintln!("dsl-wm: nothing is copied to or from the apps: {why}"),
        }
    }

    /// Finds out what the user's clipboard holds, on a thread of its own, as another program may
    /// take its time over what it copied.
    fn look_at_clipboard(&self) {
        let Some(window) = &self.clipboard else {
            return;
        };
        let (mut clipboard, door) = (window.clipboard(), self.door.clone());
        let copied = Arc::clone(&self.copied);
        let now = copied.load(Ordering::Relaxed);
        aside("dsl-wm-clip-look", move || {
            let there = clipboard.read().as_ref().map(holds);
            if copied.load(Ordering::Relaxed) == now {
                door.tell(Event::Copied(there));
            }
        });
    }

    fn hear(&mut self, event: Event) {
        match event {
            Event::Handed => {
                self.came = true;
                self.waiting += 1;
            }
            Event::Graphics(kind, pipe, kernel) => {
                self.came = true;
                if let Err(why) = self.renderers.stream_came(&kernel, kind, pipe) {
                    eprintln!("dsl-wm: an app of {kernel} does not draw with the GPU: {why}");
                }
                self.follow_windows();
            }
            // Whether that was the last one is looked at after each of these.
            Event::GraphicsEnded => {}
            Event::ServiceGone => {
                // The kernels end with the service, and every distribution on them.
                self.service_gone = true;
                for peer in self.peers.values() {
                    peer.guest.close();
                }
            }
            Event::Open(kernel, is_open) => {
                // A service that is gone has no guest left to keep.
                let _ = self.service.send(&windows_open(&kernel, is_open));
            }
            Event::Guest(GuestEvent::Refused) => self.waiting = self.waiting.saturating_sub(1),
            Event::Guest(GuestEvent::Up(guest)) => {
                self.waiting = self.waiting.saturating_sub(1);
                self.guest_up(guest);
            }
            Event::Guest(GuestEvent::Said(guest, body)) => self.said(guest, body),
            Event::Guest(GuestEvent::Gone(guest)) => self.guest_gone(guest),
            Event::Lent(guest, loan) => self.pictures(guest, |pictures| pictures.arrived(loan)),
            Event::Listed => {
                let done = self.tasks.listed(&self.shown());
                self.carry_out(done);
            }
            Event::Requests(requests) => {
                let done = self.tasks.requests(requests, Instant::now());
                self.carry_out(done);
            }
            Event::Input(event) => self.input(event),
            Event::Monitors(monitors) => {
                let done = self.tasks.monitors(monitors);
                self.carry_out(done);
            }
            Event::Copied(there) => {
                self.copied.fetch_add(1, Ordering::Relaxed);
                let names = match there {
                    Some(Holds::Text) => TEXTS.map(str::to_owned).to_vec(),
                    Some(Holds::Picture) => vec![PICTURE.to_owned()],
                    None => Vec::new(),
                };
                (self.clips).host_offers(ClipKind::Clipboard, names, Vec::new());
            }
            Event::Drawn {
                display,
                frame,
                shown,
            } => {
                if let Some(guest) = self.tasks.whose(display) {
                    self.pictures(guest, |pictures| pictures.drawn(display, frame, shown));
                }
            }
        }
    }

    fn guest_up(&mut self, guest: Guest) {
        if self.service_gone {
            guest.close();
        }
        let id = guest.id;
        let distribution = guest.distribution.clone();
        let loans = self.take_loans(&guest).map_err(|why| {
            eprintln!("dsl-wm: the windows of {distribution} stay empty: {why}");
        });
        self.clips.guest_up(guest.clone());
        let peer = Peer {
            guest,
            pictures: Pictures::default(),
            _loans: loans.ok(),
        };
        self.peers.insert(id, peer);
        let done = self.tasks.guest_up(id, &distribution, Instant::now());
        self.carry_out(done);
    }

    /// Listens for the pages the guest lends, and then tells it where.
    fn take_loans(&self, guest: &Guest) -> Result<Loans, String> {
        let mut key = [0u8; 16];
        getrandom::getrandom(&mut key).map_err(|why| why.to_string())?;
        let key = u128::from_ne_bytes(key);
        let (key_high, key_low) = ((key >> 64) as u64, key as u64);
        let (door, id) = (self.door.clone(), guest.id);
        let loans = Loans::listen(
            &self.link,
            (key_high, key_low),
            Arc::clone(&self.kernels),
            move |loan| door.tell(Event::Lent(id, loan)),
        )?;
        guest.tell(Body::MemoryLoans(MemoryLoans { key_high, key_low }));
        Ok(loans)
    }

    fn guest_gone(&mut self, guest: u32) {
        let done = self.tasks.guest_gone(guest);
        self.carry_out(done);
        self.peers.remove(&guest);
        self.gives.guest_gone(guest);
        if (self.clips.guest_gone(guest)).contains(&ClipKind::Clipboard) {
            self.look_at_clipboard();
        }
        if let Some(drag) = &mut self.drag {
            let told = drag.guest_gone(guest);
            self.drag_tells(told);
        }
    }

    fn tell(&self, guest: u32, body: Body) {
        if let Some(peer) = self.peers.get(&guest) {
            peer.guest.tell(body);
        }
    }

    fn said(&mut self, guest: u32, body: Body) {
        match body {
            Body::LentBuffer(told) => self.pictures(guest, |pictures| pictures.lent(told)),
            Body::LentBufferGone(gone) => self.pictures(guest, |pictures| pictures.gone(gone)),
            Body::MemoryFrame(frame) if self.tasks.whose(frame.display_id) == Some(guest) => {
                self.pictures(guest, |pictures| pictures.frame(frame));
            }
            Body::MemoryFrame(frame) => {
                // Its window is gone already.
                let taken = MemoryFrameTaken {
                    display_id: frame.display_id,
                    frame: frame.frame,
                };
                self.tell(guest, Body::MemoryFrameTaken(taken));
            }
            Body::ClipOffer(offer) => self.guest_copies(guest, offer),
            Body::ClipRead(read) => self.guest_pastes(guest, read),
            Body::ClipData(data) => self.clips.guest_gives(guest, data),
            Body::DragStep(DragStep { offer_id, step }) => {
                if let Some((drag, step)) = self.drag.as_mut().zip(step) {
                    let told = drag.said(guest, offer_id, &step);
                    self.drag_tells(told);
                }
            }
            Body::WindowUpdated(told) => {
                let id = told.window.as_ref().map(|window| window.task_id);
                let program = told.process_id;
                let done = self.tasks.said(guest, Body::WindowUpdated(told));
                self.carry_out(done.unwrap_or_default());
                self.mark_program(guest, id, program);
            }
            body => match self.tasks.said(guest, body) {
                Some(done) => self.carry_out(done),
                None => eprintln!("dsl-wm: a distribution said something that is not for a host"),
            },
        }
    }

    /// Says on this program's own window which program a guest's window is of, for a notice about it.
    fn mark_program(&mut self, guest: u32, id: Option<i32>, program: u32) {
        let number = id.and_then(|id| self.tasks.number(guest, id));
        let (Some(number), Some(peer)) = (number, self.peers.get(&guest)) else {
            return;
        };
        if program != 0 && self.programs.insert(number) {
            let mark = names::program_mark(&peer.guest.distribution, program);
            set_program(number, Some(mark));
        }
    }

    fn carry_out(&mut self, done: Vec<tasks::Do>) {
        let changed = !done.is_empty();
        for one in done {
            match one {
                tasks::Do::Change(change) => {
                    self.tell_windows(ManagerEventOf::<App>::Task(Box::new(change)));
                }
                tasks::Do::Word(number, word) => {
                    if let WindowWord::Pointer(look) = &word {
                        self.looks.insert(number, look.clone());
                    }
                    self.word(number, word);
                }
                // Never here: the guests place their menus.
                tasks::Do::Place(..) => {}
                tasks::Do::Tell(guest, body) => self.tell(guest, body),
                tasks::Do::Opened(display) => self.opened(display),
                tasks::Do::Ended(display) => {
                    self.renderers.forget(display);
                    self.drawers.remove(&display);
                    self.looks.remove(&(display as i32));
                    if self.programs.remove(&(display as i32)) {
                        set_program(display as i32, None);
                    }
                    for peer in self.peers.values_mut() {
                        peer.pictures.close(display);
                    }
                }
            }
        }
        if changed {
            self.follow_windows();
        }
    }

    /// The renderers know which windows there are, and how high the title bars are over them.
    fn follow_windows(&self) {
        self.renderers.windows(self.tasks.renderer_displays());
    }

    fn word(&self, task_id: i32, word: WindowWord) {
        self.tell_windows(ManagerEventOf::<App>::Word { task_id, word });
    }

    fn opened(&mut self, display: u32) {
        let Some(guest) = self.tasks.whose(display) else {
            return;
        };
        let (drawer, frames) = mpsc::channel();
        let (router, door) = (Arc::clone(&self.router), self.door.clone());
        if aside("dsl-wm-draw", move || draw(display, frames, &router, &door)) {
            self.drawers.insert(display, drawer);
            self.pictures(guest, |pictures| pictures.open(display));
        }
    }

    /// Changes the pictures of `guest`, and does what comes of it.
    fn pictures(
        &mut self,
        guest: u32,
        change: impl FnOnce(&mut Pictures<Loan>) -> Vec<memory::Do<Loan>>,
    ) {
        let Some(peer) = self.peers.get_mut(&guest) else {
            return;
        };
        for one in change(&mut peer.pictures) {
            match one {
                memory::Do::Taken(image) => {
                    (peer.guest).tell(Body::LentBufferTaken(LentBufferTaken { image }));
                }
                memory::Do::Read { display, frame } => {
                    let taken = MemoryFrameTaken {
                        display_id: display,
                        frame,
                    };
                    peer.guest.tell(Body::MemoryFrameTaken(taken));
                }
                memory::Do::Draw(frame) => {
                    let window = self.tasks.place(frame.display as i32);
                    let band = window.map_or(0, |(_, _, band)| band);
                    if let Some(drawer) = self.drawers.get(&frame.display) {
                        let _ = drawer.send((frame, band));
                    }
                }
                memory::Do::Say(what) => {
                    eprintln!("dsl-wm: {}: {what}", peer.guest.distribution);
                }
            }
        }
    }

    fn input(&mut self, event: InputEvent) {
        if let InputEvent::Pointer(pointer) = &event {
            match pointer.action {
                PointerAction::Down => self.pressed = Some(pointer.task_id),
                PointerAction::Up | PointerAction::Cancel => self.pressed = None,
                _ => {}
            }
        }
        if self.drags(&event) {
            return;
        }
        let done = self.tasks.input(event);
        self.carry_out(done);
    }

    /// The drag has the pointer, and the key that ends it. True when `event` was for it.
    fn drags(&mut self, event: &InputEvent) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let told = match event {
            InputEvent::Pointer(pointer) => match pointer.action {
                PointerAction::Up => drag.let_go(),
                PointerAction::Cancel => drag.cancelled(),
                PointerAction::Move | PointerAction::HoverMove => {
                    let place = under_pointer().and_then(|(number, (x, y))| {
                        let (guest, id, band) = self.tasks.place(number)?;
                        Some::<Place>((guest, id, (x as f32, y as f32 - band as f32)))
                    });
                    let clips = &self.clips;
                    drag.moved(place, |guest| clips.show(ClipKind::Drag, guest))
                }
                _ => Vec::new(),
            },
            InputEvent::Seat(SeatInput::Key {
                code: ESCAPE,
                down: true,
                ..
            }) => drag.cancelled(),
            _ => return false,
        };
        self.drag_tells(told);
        true
    }

    fn drag_tells(&mut self, told: Vec<Told>) {
        for (guest, offer_id, step) in told {
            let step = Some(step);
            self.tell(guest, Body::DragStep(DragStep { offer_id, step }));
        }
        if self.drag.as_ref().is_some_and(Drag::is_over) {
            self.drag = None;
            // Each window's pointer looks as its app last said.
            for number in self.shown() {
                let look = self.looks.get(&number).cloned().unwrap_or_default();
                self.word(number, WindowWord::Pointer(look));
            }
        }
    }

    /// An app of `guest` holds something to paste, or began a drag.
    fn guest_copies(&mut self, guest: u32, offer: ClipOffer) {
        match self.clips.guest_offers(guest, offer) {
            clips::Do::Offer(ClipKind::Clipboard, number, offer) => {
                let now = self.copied.fetch_add(1, Ordering::Relaxed) + 1;
                self.put_on_clipboard(number, &offer.mime_types, now);
            }
            clips::Do::Offer(ClipKind::Drag, _, offer) => {
                let Some(holder) = self.clips.holder(ClipKind::Drag) else {
                    return;
                };
                if let Some(before) = &mut self.drag {
                    let told = before.cancelled();
                    self.drag_tells(told);
                }
                let from = (self.pressed).filter(|number| {
                    (self.tasks.place(*number)).is_some_and(|(of, _, _)| of == guest)
                });
                let drag = self.drag.insert(Drag::begun(holder));
                let Some(from) = from else {
                    // The user let go before the app knew that it is a drag.
                    let told = drag.cancelled();
                    return self.drag_tells(told);
                };
                if let Some(picture) = offer.icon.and_then(tasks::picture_of) {
                    let look = PointerLook::Image(picture.into());
                    self.word(from, WindowWord::Pointer(look));
                }
            }
            clips::Do::Clear(ClipKind::Clipboard) => self.look_at_clipboard(),
            clips::Do::Clear(ClipKind::Drag) => {
                if let Some(drag) = &mut self.drag {
                    let told = drag.cancelled();
                    self.drag_tells(told);
                }
            }
            // The primary selection is the guests' own.
            _ => {}
        }
    }

    /// Puts what a guest's app copied on the user's clipboard, unless something else was copied
    /// by then.
    fn put_on_clipboard(&mut self, number: u32, offered: &[String], now: u32) {
        let Some(window) = &self.clipboard else {
            return;
        };
        let Some((what, name)) = best_of(offered) else {
            return;
        };
        let asked = What::MimeType(name.to_owned());
        let Some(content) = (self.clips).host_reads(ClipKind::Clipboard, number, asked) else {
            return;
        };
        let (mut clipboard, copied) = (window.clipboard(), Arc::clone(&self.copied));
        aside("dsl-wm-clip-take", move || {
            let put = for_clipboard(what, content).and_then(|clip| {
                if copied.load(Ordering::Relaxed) == now {
                    clipboard.write(&clip)
                } else {
                    Ok(())
                }
            });
            if let Err(why) = put {
                eprintln!("dsl-wm: what was copied in a distribution stays there: {why}");
            }
        });
    }

    fn guest_pastes(&mut self, guest: u32, read: ClipRead) {
        if self.gives.goes_on(guest, &read) {
            return;
        }
        let clips::Do::Read { guest, read, what } = self.clips.guest_reads(guest, read) else {
            return;
        };
        let Some(peer) = self.peers.get(&guest) else {
            return;
        };
        let clipboard = self.clipboard.as_ref().map(ClipboardWindow::clipboard);
        self.gives.start(peer.guest.clone(), &read, move || {
            let HostRead::Format(name) = what else {
                return Err(io::Error::other("no file was copied"));
            };
            from_clipboard(clipboard.and_then(|mut clipboard| clipboard.read()), &name)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr5_text_crosses_the_clipboard_both_ways() {
        let mut pasted = String::new();
        let host = Some(Clip::Text("one\r\ntwo".into()));
        (from_clipboard(host.clone(), "text/plain").unwrap())
            .read_to_string(&mut pasted)
            .unwrap();
        assert_eq!(pasted, "one\ntwo");
        assert!(from_clipboard(host, PICTURE).is_err());
        assert!(from_clipboard(None, "text/plain").is_err());

        let copied = for_clipboard(Holds::Text, &b"one\ntwo\r\nthree"[..]);
        assert_eq!(copied, Ok(Clip::Text("one\r\ntwo\r\nthree".into())));
        assert!(for_clipboard(Holds::Text, &[0xff, 0xfe][..]).is_err());
        let long = vec![b'a'; MAX_CLIPBOARD_BYTES + 9];
        assert!(for_clipboard(Holds::Text, &long[..]).is_err());
        assert!(for_clipboard(Holds::Picture, &b"no picture"[..]).is_err());
    }

    #[test]
    fn l_fr5_text_goes_before_a_picture_of_it() {
        let offered = ["text/html", PICTURE, "text/plain"].map(str::to_owned);
        assert_eq!(best_of(&offered), Some((Holds::Text, "text/plain")));
        assert_eq!(best_of(&offered[..2]), Some((Holds::Picture, PICTURE)));
        assert_eq!(best_of(&offered[..1]), None);
    }
}
