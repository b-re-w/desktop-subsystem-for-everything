//! DSW's window manager: the guest's windows as windows of the user's desktop.
//!
//! The kernel's process hands it what the guest says ([`dsw_link`]). That goes to the shared keeper of such windows
//! ([`dsx_window::guest_tasks`]) and from there to the shared window manager, and what the user does goes back. The pictures
//! are read where the guest has them: they are copied once, into the window's texture.
//!
//! One thread decides everything. The others wait for one thing each and tell it. The program runs as long as the kernel's
//! process keeps its connection, which is while the guest has a window.

use std::collections::HashMap;
use std::os::windows::io::{AsHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dsw_link::{connect_manager, take, Came, ToKernel};
use dsx_base::background_process::{spawn, Background};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{MemoryFrameTaken, Monitors};
use dsx_memory::{Borrowed, Lent};
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_protocol::queue::{Bell, Bells};
use dsx_transport::accept_wait::accept_until_stopped;
use dsx_transport::Stop;
use dsx_window::app_windows::AppWindows;
use dsx_window::compositor::frames::FrameRouter;
use dsx_window::compositor::hosts::{
    monitors_changed, HostLauncher, HostsLooks, ManagerEventOf, ProgramIcon, RemoteWindow,
};
use dsx_window::compositor::log::{note, use_log_names, CompositorLogger};
use dsx_window::compositor::manager_start::{
    start_manager, ManagerFrames, ManagerStart, StartedManager,
};
use dsx_window::compositor::memory_frames::MemoryFrame;
use dsx_window::compositor::resize_queue::{next_batch, DrawnFrames, ResizeQueue};
use dsx_window::compositor::window_hosts::PACKAGE_ARGUMENT;
use dsx_window::guest_tasks::told_monitors;
use dsx_window::input::seat_keys::SeatInput;
use dsx_window::input::{CaptureInput, InputEvent};
use dsx_window::lent_pictures::{self, Frame, Pages, Pictures};
use dsx_window::tasks::TaskRequest;
use dsx_window::window_monitors::{desktop_screens, monitors_may_have_changed, MonitorWindows};
use dsx_window::{input_link, scheduling};
use windows_sys::Win32::Foundation::WPARAM;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenProcess, PROCESS_DUP_HANDLE};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG, WM_QUIT,
};

use super::model::{App, Do, Tasks, GUEST};
use super::names::{self, MANAGER_LOG, PLACE_ARGUMENT, WINDOW_NAMES};

/// How long the frames are quiet before the window code calls them so. Nothing here waits for it.
const QUIET: Duration = Duration::from_secs(5);
/// The number of the one guest.
const THE_GUEST: u32 = 1;

/// The pages of a picture, which stay readable here while this is there.
struct Loan(Borrowed);

impl Pages for Loan {
    /// The guest's own address says nothing here: the pages are told from others by the number of the buffer.
    fn address(&self) -> u64 {
        0
    }
    fn at(&self) -> *const u8 {
        self.0.as_ptr()
    }
    fn length(&self) -> usize {
        self.0.len()
    }
}

enum Event {
    Said(Body),
    Lent(Loan),
    /// The kernel's process wants no windows any more, or is gone.
    Over,
    /// The window manager's list of windows changed.
    Listed,
    Requests(Vec<TaskRequest>),
    Input(InputEvent),
    Monitors(Monitors),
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

/// Starts each app's window program.
struct Launcher {
    program: PathBuf,
    place: String,
}

impl HostLauncher<App> for Launcher {
    fn start(&mut self, package: &str, _app: Option<&App>) -> Result<(), String> {
        let mut start = Background::new(&self.program);
        let words = [PLACE_ARGUMENT, &self.place, PACKAGE_ARGUMENT, package];
        start.args = words.map(str::to_owned).to_vec();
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

/// The thread that draws one window's frames, which waits for the window's own program: another app's window waits for
/// none of it.
type Drawer = mpsc::Sender<(Frame<Loan>, u32)>;

struct Manager {
    door: Door,
    kernel: ToKernel,
    events: mpsc::Sender<ManagerEventOf<App>>,
    router: Arc<FrameRouter<RemoteWindow>>,
    listing: Arc<Mutex<Vec<i32>>>,
    tasks: Tasks,
    pictures: Pictures<Loan>,
    drawers: HashMap<u32, Drawer>,
    logger: Option<Arc<CompositorLogger>>,
    is_over: bool,
}

/// Runs the window manager of the kernel's process `kernel`, which waits for it at `place`, until that one wants no windows
/// any more.
pub fn run(place: &str, kernel: u32) -> Result<(), String> {
    use_log_names(&MANAGER_LOG);
    let logger = CompositorLogger::open(dsw_system::kept::folder()?.join("windows.log"));
    let logger = logger.ok().map(Arc::new);
    if let Err(why) = scheduling::raise_this_process() {
        note(logger.as_deref(), &why);
    }
    // Places on the desktop are its pixels.
    // SAFETY: takes no pointers, and is this thread's own.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: a plain call, whose handle is this one's from then on.
    let process = unsafe {
        let process = OpenProcess(PROCESS_DUP_HANDLE, 0, kernel);
        if process.is_null() {
            let why = std::io::Error::last_os_error();
            return Err(format!("the kernel's process is not to be reached: {why}"));
        }
        OwnedHandle::from_raw_handle(process)
    };
    // The places of this one's own, so that another window manager's programs are not among them.
    let own = format!("{place}-{}", std::process::id());
    let bind = |place: String| {
        LinkListener::bind(&place, Carries::Frames, None).map_err(|why| format!("{place}: {why}"))
    };
    let (hosts, input) = (bind(names::hosts(&own))?, bind(names::input(&own))?);
    let program = std::env::current_exe().map_err(|why| why.to_string())?;
    let (mut from_kernel, to_kernel) = connect_manager(place)?;

    let (to, events) = mpsc::channel();
    let door = Door(to);
    let stop = Stop::new();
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
            // Nothing is drawn by a renderer yet: every picture comes out of the guest's memory.
            present: Arc::new(|_| Ok(())),
            luid: Arc::new(|| None),
            forget: Box::new(|_| {}),
            generation: Box::new(|| 0),
            on_device_change: Box::new(|_| {}),
        }),
        lazy_devices: true,
        quiet: QUIET,
        launcher: Box::new(Launcher {
            program: program.with_file_name(names::APP_WINDOW),
            place: own,
        }),
        listener: Box::new(hosts),
        stop: stop.clone(),
        logger: logger.clone(),
        listing: Arc::clone(&listing),
        listed,
        gpu_resets_seen: Arc::default(),
        sized: None,
        shown: Box::new(|_| {}),
        looks: HostsLooks {
            build: "dsw-wm",
            names: &WINDOW_NAMES,
            model: &GUEST.display,
        },
        names: &WINDOW_NAMES,
        places: None,
        open_app_page: |_| Err("DSW has no page for an app".to_owned()),
        trim_wake: Arc::default(),
        fronts: None,
        media_pressed: None,
        recover: None,
        drawn: drawn.clone(),
    });
    let mut manager = Manager {
        door: door.clone(),
        kernel: to_kernel,
        events: to_windows,
        router,
        listing,
        tasks: Tasks::default(),
        pictures: Pictures::default(),
        drawers: HashMap::new(),
        logger: logger.clone(),
        is_over: false,
    };
    manager.tell_windows(ManagerEventOf::<App>::Sync(Vec::new()));
    manager.tell_windows(ManagerEventOf::<App>::AppWindows(AppWindows::default()));
    manager.tell_windows(ManagerEventOf::<App>::MonitorsChanged);
    let done = manager.tasks.guest_up(THE_GUEST, "", Instant::now());
    manager.carry_out(done);

    let mut threads = Threads(windows);
    threads.start("dsw-wm-listed", {
        let (door, stop) = (door.clone(), stop.clone());
        move || {
            let _ends = stop.close_on_stop(bell.closer());
            let mut seen = 0;
            while bell.wait(&mut seen) {
                door.tell(Event::Listed);
            }
        }
    })?;
    threads.start("dsw-wm-requests", {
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
    threads.start("dsw-wm-input", {
        let (door, stop, logger) = (door.clone(), stop.clone(), logger.clone());
        move || serve_input(input, &stop, &door, logger)
    })?;
    let desktop = Desktop::follow(&door, &mut threads)?;
    let leave = from_kernel.closer().map_err(|why| why.to_string())?;
    threads.start("dsw-wm-kernel", move || {
        loop {
            let event = match take(&mut *from_kernel) {
                Ok(Came::Said(body)) => Event::Said(body),
                Ok(Came::Lent(bytes)) => {
                    let lent = Lent::read(&mut &bytes[..]);
                    match lent.and_then(|lent| Borrowed::new(&lent, process.as_handle())) {
                        Ok(pages) => Event::Lent(Loan(pages)),
                        Err(why) => {
                            note(logger.as_deref(), &format!("a picture is not read: {why}"));
                            break;
                        }
                    }
                }
                Err(_) => break,
            };
            door.tell(event);
        }
        door.tell(Event::Over);
    })?;

    // The windows are closed before this ends: their programs would look for another window manager otherwise.
    while !(manager.is_over && manager.shown().is_empty()) {
        let Ok(event) = events.recv() else { break };
        manager.hear(event);
    }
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
        let thread = std::thread::Builder::new().name(name.to_owned());
        let thread = thread.spawn(work).map_err(|why| format!("{name}: {why}"))?;
        self.0.push(thread);
        Ok(())
    }
}

/// Takes what the user does in the windows from the apps' window programs.
fn serve_input(
    mut listener: LinkListener,
    stop: &Stop,
    door: &Door,
    logger: Option<Arc<CompositorLogger>>,
) {
    let say = |why: &dyn std::fmt::Display| {
        note(
            logger.as_deref(),
            &format!("a window's input does not come: {why}"),
        )
    };
    let ended = accept_until_stopped(
        &mut listener,
        stop,
        |why| say(why),
        |mut connection, hold| {
            let (door, stop) = (door.clone(), stop.clone());
            let thread = std::thread::Builder::new().name("dsw-wm-input".to_owned());
            let started = thread.spawn(move || {
                let _hold = hold;
                let Ok(closer) = connection.closer() else {
                    return;
                };
                let _closing = stop.close_on_stop(closer);
                scheduling::raise_this_thread();
                while let Ok(frame) = connection.recv(None) {
                    // What is no input is another build's, and nothing behind it is clearer.
                    let Ok(event) = input_link::decode(&frame) else {
                        break;
                    };
                    door.tell(Event::Input(event));
                }
            });
            if let Err(why) = started {
                say(&why);
            }
        },
    );
    if let Err(why) = ended {
        say(&why);
    }
}

thread_local! {
    /// The way of the hidden windows' thread in.
    static HEARING: std::cell::RefCell<Option<Door>> = const { std::cell::RefCell::new(None) };
}

fn say_monitors() {
    HEARING.with(|door| {
        if let Some(door) = &*door.borrow() {
            door.tell(Event::Monitors(told_monitors(&desktop_screens(), false)));
        }
    });
}

fn heard(message: u32, wparam: WPARAM) {
    if monitors_may_have_changed(message, wparam) {
        monitors_changed();
        say_monitors();
    }
}

/// The hidden windows that hear of the monitors.
struct Desktop(u32);

impl Desktop {
    fn follow(door: &Door, threads: &mut Threads) -> Result<Desktop, String> {
        let door = door.clone();
        let (ready, is_ready) = mpsc::channel();
        threads.start("dsw-wm-desktop", move || {
            HEARING.with(|hearing| *hearing.borrow_mut() = Some(door));
            let mut windows = MonitorWindows::open(WINDOW_NAMES.window_manager_class, heard);
            // As they are now: a change before the windows were there was heard by none.
            say_monitors();
            // The windows made this thread's queue, which a message to the thread needs.
            // SAFETY: takes nothing.
            let _ = ready.send((unsafe { GetCurrentThreadId() }, windows.is_some()));
            let Some(windows) = &mut windows else { return };
            let mut message = MSG::default();
            // SAFETY: this thread's own messages, into the local.
            while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
                // SAFETY: a message that just came.
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                windows.follow_monitors();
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
        // The guest may write there again from here on.
        drop(layers);
        drop(frame);
        door.tell(Event::Drawn {
            display,
            frame: number,
            shown,
        });
    }
}

/// Whether the guest does something for what the shared code says to it. The rest is for guests of another kind.
fn is_for_guest(body: &Body) -> bool {
    matches!(
        body,
        Body::WindowConfigure(_)
            | Body::CloseWindow(_)
            | Body::Monitors(_)
            | Body::RequestFrame(_)
            | Body::MemoryFrameTaken(_)
            | Body::ImeComposition(_)
            | Body::ImeCommit(_)
            | Body::ImeDeleteSurrounding(_)
    )
}

impl Manager {
    fn tell_windows(&self, event: ManagerEventOf<App>) {
        // It ends only with this program.
        let _ = self.events.send(event);
    }

    /// The windows that are open.
    fn shown(&self) -> Vec<i32> {
        let listing = self.listing.lock();
        listing.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn say(&self, what: &str) {
        note(self.logger.as_deref(), what);
    }

    fn hear(&mut self, event: Event) {
        match event {
            Event::Said(body) => self.said(body),
            Event::Lent(loan) => self.change(|pictures| pictures.arrived(loan)),
            Event::Over => {
                self.is_over = true;
                let done = self.tasks.guest_gone(THE_GUEST);
                self.carry_out(done);
            }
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
            Event::Drawn {
                display,
                frame,
                shown,
            } => self.change(|pictures| pictures.drawn(display, frame, shown)),
        }
    }

    fn said(&mut self, body: Body) {
        match body {
            Body::LentBuffer(told) => self.change(|pictures| pictures.lent(told)),
            Body::LentBufferGone(gone) => self.change(|pictures| pictures.gone(gone)),
            Body::MemoryFrame(mut frame) => {
                // The guest knows its pictures by its own number of the window.
                let id = i32::try_from(frame.display_id).unwrap_or(0);
                match self.tasks.number(THE_GUEST, id) {
                    Some(number) => {
                        frame.display_id = number as u32;
                        self.change(|pictures| pictures.frame(frame));
                    }
                    // Its window is gone already.
                    None => self.kernel.say(Body::MemoryFrameTaken(MemoryFrameTaken {
                        display_id: frame.display_id,
                        frame: frame.frame,
                    })),
                }
            }
            body => {
                let done = self.tasks.said(THE_GUEST, body);
                self.carry_out(done.unwrap_or_default());
            }
        }
    }

    fn carry_out(&mut self, done: Vec<Do>) {
        for one in done {
            match one {
                Do::Change(change) => {
                    self.tell_windows(ManagerEventOf::<App>::Task(Box::new(change)));
                }
                Do::Word(task_id, word) => {
                    self.tell_windows(ManagerEventOf::<App>::Word { task_id, word });
                }
                // The guest places its menus itself: this host says where every window is.
                Do::Place(..) => {}
                Do::Tell(_, body) if is_for_guest(&body) => self.kernel.say(body),
                Do::Tell(..) => {}
                Do::Opened(display) => self.opened(display),
                Do::Ended(display) => {
                    self.drawers.remove(&display);
                    self.pictures.close(display);
                }
            }
        }
    }

    fn opened(&mut self, display: u32) {
        let (drawer, frames) = mpsc::channel();
        let (router, door) = (Arc::clone(&self.router), self.door.clone());
        let thread = std::thread::Builder::new().name("dsw-wm-draw".to_owned());
        match thread.spawn(move || draw(display, frames, &router, &door)) {
            Ok(_) => {
                self.drawers.insert(display, drawer);
                self.change(|pictures| pictures.open(display));
            }
            Err(why) => self.say(&format!("a window stays empty: {why}")),
        }
    }

    /// Changes the pictures, and does what comes of it.
    fn change(&mut self, change: impl FnOnce(&mut Pictures<Loan>) -> Vec<lent_pictures::Do<Loan>>) {
        for one in change(&mut self.pictures) {
            match one {
                // The kernel's process has the pages already when it says so.
                lent_pictures::Do::Taken(_) => {}
                lent_pictures::Do::Read { display, frame } => {
                    if let Some((_, id, _)) = self.tasks.place(display as i32) {
                        let display_id = id as u32;
                        let taken = MemoryFrameTaken { display_id, frame };
                        self.kernel.say(Body::MemoryFrameTaken(taken));
                    }
                }
                lent_pictures::Do::Draw(frame) => {
                    let window = self.tasks.place(frame.display as i32);
                    let band = window.map_or(0, |(_, _, band)| band);
                    if let Some(drawer) = self.drawers.get(&frame.display) {
                        let _ = drawer.send((frame, band));
                    }
                }
                lent_pictures::Do::Say(what) => self.say(&what),
            }
        }
    }

    /// The guest hears the user's keyboard and pointer as its own, by its input driver, so these go to the kernel's process
    /// with the guest's own number of the window.
    fn input(&mut self, mut event: InputEvent) {
        if matches!(event, InputEvent::Ime(_)) {
            // Text goes into the app itself, and the kernel's process keeps it and the keys in their order.
            let done = self.tasks.input(event);
            return self.carry_out(done);
        }
        let number = event.task_id();
        let Some((_, id, band)) = self.tasks.place(number) else {
            return;
        };
        match &mut event {
            InputEvent::Pointer(pointer) => {
                pointer.task_id = id;
                pointer.y -= band as f32;
            }
            InputEvent::Capture(CaptureInput::Pointer(pointer)) => pointer.task_id = id,
            InputEvent::Capture(CaptureInput::Release { task_id })
            | InputEvent::Seat(SeatInput::Key { task_id, .. }) => *task_id = id,
            // The guest has the layout that its user chose there.
            _ => return,
        }
        self.kernel.does(&event);
    }
}
