//! The window manager on Windows ([`super::wm`]). The apps' pixels are read where they are
//! ([`super::loans`], [`super::memory`]): they are copied once, into the window's texture. What
//! an app drew with the GPU a renderer copies there, on the GPU ([`super::renderers`]).

use std::collections::{HashMap, HashSet};
use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;

use dsl_base_protocol::WINDOWS_LINK;
use dsx_base::background_process::{spawn, Background};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{LentBufferTaken, MemoryFrameTaken, MemoryLoans};
use dsx_process::link_listener::{connect, Carries};
use dsx_protocol::queue::{Bell, Bells};
use dsx_renderer::GraphicsStreamKind;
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
use dsx_window::compositor::resize_queue::DrawnFrames;
use dsx_window::compositor::window_hosts::PACKAGE_ARGUMENT;
use dsx_window::input::PointerEvent;
use dsx_window::scheduling;
use dsx_window::window_monitors::{desktop_screens, monitors_may_have_changed, MonitorWindows};
use dsx_window::window_words::WindowWord;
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

use super::guests::Guest;
use super::handed::{taken, windows_open, Calls, Handed, Taken};
use super::loans::{Kernels, Loan, Loans};
use super::memory::{self, Frame, Pictures};
use super::names::{self, MANAGER_LOG, STATE_ARGUMENT, WINDOW_NAMES};
use super::renderers::{textures_on, OnThisComputer, Renderers};
use super::tasks::{self, App, Change, Tasks, GUEST};
use super::wm::{self, aside, Door, Event, Host, Manager, Threads};
use crate::channels::{self, Caller};

/// How long the frames are quiet before the window code calls them so. Nothing here waits for it.
const QUIET: Duration = Duration::from_secs(5);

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

/// What only this host's window manager hears of.
enum Own {
    /// An app that draws with the GPU connected, or its kernel for it; and one may be gone.
    Graphics(GraphicsStreamKind, OwnedHandle, String),
    GraphicsEnded,
    Lent(u32, Loan),
    Drawn {
        display: u32,
        frame: u64,
        shown: bool,
    },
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

/// Windows' desktop, and the way of the apps' own memory to it.
struct Desktop {
    door: Door<Own>,
    link: String,
    kernels: Arc<Kernels>,
    events: mpsc::Sender<ManagerEventOf<App>>,
    router: Arc<FrameRouter<RemoteWindow>>,
    listing: Arc<Mutex<Vec<i32>>>,
    peers: HashMap<u32, Peer>,
    drawers: HashMap<u32, Drawer>,
    renderers: Renderers<OnThisComputer>,
    /// The windows whose program is noted ([`set_program`]).
    programs: HashSet<i32>,
    /// The way to the service, which is told whether a window is open.
    service: Box<dyn FrameSender>,
}

impl Desktop {
    fn tell(&self, event: ManagerEventOf<App>) {
        // It ends only with this program.
        let _ = self.events.send(event);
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
            move |loan| door.tell(Event::Own(Own::Lent(id, loan))),
        )?;
        guest.tell(Body::MemoryLoans(MemoryLoans { key_high, key_low }));
        Ok(loans)
    }

    /// Changes the pictures of `guest`, and does what comes of it.
    fn pictures(
        &mut self,
        guest: u32,
        tasks: &Tasks,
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
                    let window = tasks.place(frame.display as i32);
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
}

impl Host for Desktop {
    type Own = Own;

    fn hear(&mut self, own: Own, tasks: &Tasks) -> bool {
        match own {
            Own::Graphics(kind, pipe, kernel) => {
                if let Err(why) = self.renderers.stream_came(&kernel, kind, pipe) {
                    eprintln!("dsl-wm: an app of {kernel} does not draw with the GPU: {why}");
                }
                self.windows_changed(tasks);
                return true;
            }
            // Whether that was the last one is looked at after each of these.
            Own::GraphicsEnded => {}
            Own::Lent(guest, loan) => {
                self.pictures(guest, tasks, |pictures| pictures.arrived(loan));
            }
            Own::Drawn {
                display,
                frame,
                shown,
            } => {
                if let Some(guest) = tasks.whose(display) {
                    self.pictures(guest, tasks, |pictures| {
                        pictures.drawn(display, frame, shown)
                    });
                }
            }
        }
        false
    }

    fn change(&self, change: Change) {
        self.tell(ManagerEventOf::<App>::Task(Box::new(change)));
    }

    fn word(&self, task_id: i32, word: WindowWord) {
        self.tell(ManagerEventOf::<App>::Word { task_id, word });
    }

    fn shown(&self) -> Vec<i32> {
        let listing = self.listing.lock();
        listing.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn under_pointer(&self, _moved: &PointerEvent) -> Option<(i32, (i32, i32))> {
        under_pointer()
    }

    fn guest_up(&mut self, guest: &Guest) {
        let loans = self.take_loans(guest).map_err(|why| {
            let distribution = &guest.distribution;
            eprintln!("dsl-wm: the windows of {distribution} stay empty: {why}");
        });
        let peer = Peer {
            guest: guest.clone(),
            pictures: Pictures::default(),
            _loans: loans.ok(),
        };
        self.peers.insert(guest.id, peer);
    }

    fn guest_gone(&mut self, guest: u32) {
        self.peers.remove(&guest);
    }

    fn said(&mut self, guest: u32, body: Body, tasks: &Tasks) -> Option<Body> {
        match body {
            Body::LentBuffer(told) => self.pictures(guest, tasks, |pictures| pictures.lent(told)),
            Body::LentBufferGone(gone) => {
                self.pictures(guest, tasks, |pictures| pictures.gone(gone));
            }
            Body::MemoryFrame(frame) if tasks.whose(frame.display_id) == Some(guest) => {
                self.pictures(guest, tasks, |pictures| pictures.frame(frame));
            }
            Body::MemoryFrame(frame) => {
                // Its window is gone already.
                let taken = MemoryFrameTaken {
                    display_id: frame.display_id,
                    frame: frame.frame,
                };
                if let Some(peer) = self.peers.get(&guest) {
                    peer.guest.tell(Body::MemoryFrameTaken(taken));
                }
            }
            body => return Some(body),
        }
        None
    }

    fn opened(&mut self, display: u32, tasks: &Tasks) {
        let Some(guest) = tasks.whose(display) else {
            return;
        };
        let (drawer, frames) = mpsc::channel();
        let (router, door) = (Arc::clone(&self.router), self.door.clone());
        if aside("dsl-wm-draw", move || draw(display, frames, &router, &door)) {
            self.drawers.insert(display, drawer);
            self.pictures(guest, tasks, |pictures| pictures.open(display));
        }
    }

    fn ended(&mut self, display: u32) {
        self.renderers.forget(display);
        self.drawers.remove(&display);
        if self.programs.remove(&(display as i32)) {
            set_program(display as i32, None);
        }
        for peer in self.peers.values_mut() {
            peer.pictures.close(display);
        }
    }

    /// The renderers know which windows there are, and how high the title bars are over them.
    fn windows_changed(&self, tasks: &Tasks) {
        self.renderers.windows(tasks.renderer_displays());
    }

    fn mark_program(&mut self, number: i32, distribution: &str, program: u32) {
        if self.programs.insert(number) {
            set_program(number, Some(names::program_mark(distribution, program)));
        }
    }

    fn is_used(&self) -> bool {
        self.renderers.are_used()
    }

    fn say_open(&mut self, kernel: &str, is_open: bool) {
        let _ = self.service.send(&windows_open(kernel, is_open));
    }
}

/// Runs the window manager of the state `state`, whose service hands connections over at `from`,
/// until nothing is left to show.
pub fn run(state: &Path, from: &str, _arguments: &[String]) -> Result<(), String> {
    use_log_names(&MANAGER_LOG);
    if let Err(why) = scheduling::raise_this_process() {
        eprintln!("dsl-wm: {why}");
    }
    // Places on the desktop are its pixels.
    // SAFETY: takes no pointers, and is this thread's own.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let hosts = channels::bind(&names::hosts(state), Carries::Frames, Caller::User)?;
    let input = channels::bind(&names::input(state), Carries::Frames, Caller::User)?;
    let drags = channels::bind(&names::drags(state), Carries::Frames, Caller::User)?;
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

    let host = Desktop {
        door: door.clone(),
        link: channels::link(state, WINDOWS_LINK),
        kernels: Arc::clone(&kernels),
        events: to_windows,
        renderers: Renderers::new(
            OnThisComputer {
                state: state.to_owned(),
                router: Arc::clone(&router),
            },
            {
                let door = Mutex::new(door.clone());
                Arc::new(move || {
                    let door = door.lock().unwrap_or_else(PoisonError::into_inner);
                    door.tell(Event::Own(Own::GraphicsEnded));
                })
            },
        ),
        router,
        listing,
        peers: HashMap::new(),
        drawers: HashMap::new(),
        programs: HashSet::new(),
        service: to_service,
    };
    let mut manager = Manager::new(door.clone(), host, state);
    // There is no guest yet, and no settings of the windows but the window manager's own.
    manager.host.tell(ManagerEventOf::<App>::Sync(Vec::new()));
    manager
        .host
        .tell(ManagerEventOf::<App>::AppWindows(AppWindows::default()));
    // It says how high its title bar is with this, before any window opens. A first window would open
    // without the title bar otherwise, and change its size twice once the app has drawn.
    manager.host.tell(ManagerEventOf::<App>::MonitorsChanged);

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
    let desktop = Watch::follow(&door, &mut threads)?;
    manager.follow_clipboard();

    let (hand, handed) = dsx_protocol::queue::channel();
    let hears = wm::Hears {
        input,
        drags,
        requests,
        drawn,
        handed: Handed::new(handed),
    };
    wm::hear(
        &mut threads,
        &door,
        &stop,
        hears,
        scheduling::raise_this_thread,
    )?;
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
                Calls::Graphics(kind) => door.tell(Event::Own(Own::Graphics(kind, pipe, kernel))),
            }
        }
        door.tell(Event::ServiceGone);
    })?;

    manager.decide(&events);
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

thread_local! {
    /// The way of the hidden windows' thread in.
    static HEARING: std::cell::RefCell<Option<Door<Own>>> = const { std::cell::RefCell::new(None) };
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
struct Watch(u32);

impl Watch {
    fn follow(door: &Door<Own>, threads: &mut Threads) -> Result<Watch, String> {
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
            Ok((thread, true)) => Ok(Watch(thread)),
            _ => Err("no window hears of the monitors".to_owned()),
        }
    }
}

impl Drop for Watch {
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
    door: &Door<Own>,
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
        door.tell(Event::Own(Own::Drawn {
            display,
            frame: number,
            shown,
        }));
    }
}
