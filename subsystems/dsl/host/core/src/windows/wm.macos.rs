//! The window manager on a Mac ([`super::wm`]). The guests lay their windows out themselves, in memory they
//! share, and what changed of a picture is copied from there once, into the surface its window shows.
//!
//! The main thread runs AppKit, which says of the screens and of what the user copied, and makes what a
//! program pastes. One thread is the shared window manager's, and one decides ([`super::wm`]).

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;

use dsx_files::passing::Passing;
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{BufferFormats, BufferReleased, WindowFrame, WindowImage};
use dsx_memory::Gathered;
use dsx_process::link_listener::{connect_passing, Carries, Keeper, LinkListener};
use dsx_protocol::control::RequestTaskFrame;
use dsx_renderer::GraphicsStreamKind;
use dsx_transport::local::{LocalListener, Peer};
use dsx_transport::{Closer, Connection, Listener, Stop, TransportError};
use dsx_window::app_windows::AppWindows;
use dsx_window::compositor::frame_stall::Stall;
use dsx_window::compositor::resize_queue::DrawnFrames;
use dsx_window::compositor::surface_port::SurfacePorts;
use dsx_window::compositor::window_manager::{Manager as Windows, ManagerEvent};
use dsx_window::input::PointerEvent;
use dsx_window::program_names;
use dsx_window::tasks::{PinShortcutRequest, TaskRequest};
use dsx_window::window_words::WindowWord;
use dsx_window::wm::covers::Covers;
use dsx_window::wm::hosts::{self, Wake};
use dsx_window::wm::manager::{run_loop, MacPlatform, ManagerSide, Wakes};
use dsx_window::wm::present::Presenter;
use dsx_window::wm::{application, screens};

use super::buffer_link::{self, BufferEvent, Shows};
use super::bundles::Bundles;
use super::guests::Guest;
use super::handed::{taken, windows_open, Calls, Handed, Taken};
use super::names::{self, MANAGER_NAMES, PICTURES_ARGUMENT};
use super::program::value;
use super::renderers::{OnThisComputer, Renderers};
use super::tasks::{self, App, Change, Tasks, GUEST};
use super::wm::{self, aside, Door, Event, Host, Manager, Threads};
use crate::channels::{self, Caller};
use crate::layout;

type Waking = Wake<App, PinShortcutRequest>;

/// What the shared window manager asks of DSL.
struct Side(Bundles);

impl ManagerSide<App, PinShortcutRequest> for Side {
    fn start_host(&mut self, package: &str, app: Option<&App>) -> Result<(), String> {
        self.0.start(package, app)
    }

    /// An app's bundle is made when its window program starts.
    fn installed(&mut self, _apps: &[App]) {}

    fn pin_requested(&mut self, request: &PinShortcutRequest) -> Result<(), TaskRequest> {
        // An app's entry in Launchpad is its shortcut.
        Err(TaskRequest::AnswerPinShortcut {
            request_id: request.request_id,
            accepted: false,
        })
    }

    /// DSL has no page for an app.
    fn app_page_url(&self, _package: &str) -> Option<String> {
        None
    }

    /// A distribution's apps draw again by themselves when their GPU is lost.
    fn renderer_generation(&mut self) -> u64 {
        0
    }

    fn recover(&mut self, stall: &Stall, _packages: Vec<String>) {
        eprintln!("dsl-wm: the apps' windows stopped: {stall:?}");
    }
}

/// The window programs' place, which only the user's own programs reach.
struct Hosts(LinkListener);

/// The user this program runs as, as the window programs' listener names one.
fn own_user() -> String {
    // SAFETY: takes nothing and cannot fail.
    format!("uid:{}", unsafe { libc::geteuid() })
}

impl LocalListener for Hosts {
    fn accept(
        &mut self,
        timeout: Option<Duration>,
    ) -> Result<(Box<dyn Connection>, Peer), TransportError> {
        // The place turned everybody else away already.
        let user = own_user();
        self.0.accept(timeout).map(|connection| {
            let peer = Peer {
                user,
                administrator: false,
            };
            (connection, peer)
        })
    }

    fn closer(&self) -> Closer {
        self.0.closer()
    }
}

/// What a compositor says of its pictures.
struct Pictures(Mutex<Door<Own>>);

/// What only a Mac's window manager hears of.
pub enum Own {
    Picture(BufferEvent),
    /// The window of this display takes frames and has none.
    Empty(u32),
    /// The window of this display takes no frames now.
    Forgotten(u32),
    /// An app that draws with the GPU connected, or its kernel for it; and one may be gone.
    Graphics(GraphicsStreamKind, UnixStream, String),
    GraphicsEnded,
}

impl Shows for Pictures {
    fn show(&self, event: BufferEvent) {
        let door = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        door.tell(Event::Own(Own::Picture(event)));
    }
}

/// A picture of a guest's, in the memory it shares.
struct Picture {
    memory: Gathered,
    about: WindowImage,
}

impl Picture {
    /// Fails for one that does not lie in its memory.
    fn new(about: WindowImage, memory: &OwnedFd) -> Result<Picture, String> {
        let plane = about.planes.first().ok_or("it says no place")?;
        let end = u64::from(plane.offset) + u64::from(plane.stride) * u64::from(about.height);
        let file = std::fs::File::from(memory.try_clone().map_err(|why| why.to_string())?);
        let length = file.metadata().map_err(|why| why.to_string())?.len();
        let fits = about.width > 0 && about.height > 0 && plane.stride / 4 >= about.width;
        if !fits || end > length {
            return Err("it is not within its memory".to_owned());
        }
        let length = usize::try_from(end).map_err(|why| why.to_string())?;
        let memory =
            Gathered::of_file(memory.as_fd(), length, false).map_err(|why| why.to_string())?;
        Ok(Picture { memory, about })
    }

    /// Its rows, from the first pixel on, and how long each is.
    fn rows(&self) -> (&[u8], usize) {
        let plane = &self.about.planes[0];
        let (offset, stride) = (plane.offset as usize, plane.stride as usize);
        let length = stride * self.about.height as usize;
        // SAFETY: within the memory, as `new` found, which stays while this does. The guest draws in it
        // only once it is told that it was read; one that does so before mixes its own pixels.
        let rows = unsafe { std::slice::from_raw_parts(self.memory.as_ptr().add(offset), length) };
        (rows, stride)
    }
}

/// A Mac's desktop, and the way of the guests' pictures to it.
struct Desktop {
    events: mpsc::Sender<Waking>,
    listing: Arc<Mutex<Vec<i32>>>,
    presenter: Arc<Presenter>,
    guests: HashMap<u32, Guest>,
    /// By the window's display and the picture's number.
    pictures: HashMap<(u32, u32), Picture>,
    renderers: Renderers<OnThisComputer>,
    /// The way to the service, which is told whether a window is open.
    service: Passing,
}

impl Desktop {
    fn tell(&self, event: ManagerEvent<Arc<hosts::HostLink>, App, PinShortcutRequest>) {
        // It ends only with this program.
        let _ = self.events.send(Wake::Manager(event));
    }

    fn frame(&self, frame: &WindowFrame, tasks: &Tasks) {
        let (display_id, image) = (frame.display_id, frame.image);
        if let Some(picture) = self.pictures.get(&(display_id, image)) {
            let (rows, stride) = picture.rows();
            let size = (
                frame.width.min(picture.about.width),
                frame.height.min(picture.about.height),
            );
            let changed = (frame.damage).map(|part| [part.left, part.top, part.right, part.bottom]);
            self.presenter.rows(display_id, size, rows, stride, changed);
        }
        // The guest may draw in it again.
        if let Some(guest) = (tasks.whose(display_id)).and_then(|guest| self.guests.get(&guest)) {
            guest.tell(Body::BufferReleased(BufferReleased { display_id, image }));
        }
    }
}

impl Host for Desktop {
    type Own = Own;

    fn hear(&mut self, own: Own, tasks: &Tasks) -> bool {
        let picture = match own {
            Own::Picture(picture) => picture,
            Own::Empty(display) => {
                // An app draws a frame once, so whoever has what it drew lays it out again.
                let window = tasks.place(display as i32);
                if let Some((guest, task_id, _)) = window {
                    if let Some(guest) = self.guests.get(&guest) {
                        guest.tell(Body::RequestFrame(RequestTaskFrame { task_id }));
                    }
                }
                return false;
            }
            Own::Forgotten(display) => {
                self.renderers.let_go(display);
                return false;
            }
            Own::Graphics(kind, stream, kernel) => {
                if let Err(why) = self.renderers.stream_came(&kernel, kind, stream.into()) {
                    eprintln!("dsl-wm: an app of {kernel} does not draw with the GPU: {why}");
                }
                self.windows_changed(tasks);
                return true;
            }
            // Whether that was the last one is looked at after each of these.
            Own::GraphicsEnded => return false,
        };
        match picture {
            // Of a window that is gone already.
            BufferEvent::Memory(about, _) if tasks.whose(about.display_id).is_none() => {}
            BufferEvent::Memory(about, memory) => {
                let key = (about.display_id, about.image);
                match Picture::new(about, &memory) {
                    Ok(picture) => drop(self.pictures.insert(key, picture)),
                    Err(why) => eprintln!("dsl-wm: a picture of an app is not shown: {why}"),
                }
            }
            BufferEvent::Gone { display, image } => {
                self.pictures.remove(&(display, image));
            }
            BufferEvent::Frame(frame) => self.frame(&frame, tasks),
            BufferEvent::Image(..) => {
                eprintln!("dsl-wm: a distribution drew with a GPU that this host did not give it");
            }
        }
        false
    }

    fn change(&self, change: Change) {
        self.tell(ManagerEvent::Task(Box::new(change)));
    }

    fn word(&self, task_id: i32, word: WindowWord) {
        self.tell(ManagerEvent::Word { task_id, word });
    }

    fn shown(&self) -> Vec<i32> {
        let listing = self.listing.lock();
        listing.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The window that has the button: once the pointer leaves it, the desktop has the drag, and says
    /// itself which window it is over.
    fn under_pointer(&self, moved: &PointerEvent) -> Option<(i32, (i32, i32))> {
        Some((moved.task_id, (moved.x as i32, moved.y as i32)))
    }

    fn guest_up(&mut self, guest: &Guest) {
        // Its compositor draws what the renderer does not: no buffer of a GPU is shown as it is.
        guest.tell(Body::BufferFormats(BufferFormats::default()));
        self.guests.insert(guest.id, guest.clone());
    }

    fn guest_gone(&mut self, guest: u32) {
        self.guests.remove(&guest);
    }

    fn said(&mut self, _guest: u32, body: Body, _tasks: &Tasks) -> Option<Body> {
        Some(body)
    }

    /// The pictures' own thread shows the frames as they come.
    fn opened(&mut self, _display: u32, _tasks: &Tasks) {}

    fn ended(&mut self, display: u32) {
        self.renderers.forget(display);
        self.pictures.retain(|(of, _), _| *of != display);
    }

    /// The renderers know which windows there are.
    fn windows_changed(&self, tasks: &Tasks) {
        self.renderers.windows(tasks.renderer_displays());
    }

    /// A notice on a Mac is over no window.
    fn mark_program(&mut self, _number: i32, _distribution: &str, _program: u32) {}

    fn is_used(&self) -> bool {
        self.renderers.are_used()
    }

    fn say_open(&mut self, kernel: &str, is_open: bool) {
        let _ = self.service.send(&windows_open(kernel, is_open), None);
    }
}

/// Runs the window manager of the state `state`, whose service hands connections over at `from`,
/// until nothing is left to show. On the main thread.
pub fn run(state: &Path, from: &str, arguments: &[String]) -> Result<(), String> {
    program_names::set(MANAGER_NAMES);
    let pictures = value(arguments, PICTURES_ARGUMENT)?;
    let (state, from) = (state.to_owned(), from.to_owned());
    let (done, ended) = mpsc::channel();
    application::run(move || {
        std::thread::Builder::new()
            .name("dsl-wm-decides".into())
            .spawn(move || {
                let _ = done.send(serve(&state, &from, pictures));
                application::end();
            })
            .map(drop)
            .map_err(|why| why.to_string())
    })?;
    (ended.recv()).unwrap_or_else(|_| Err("the window manager's thread failed".to_owned()))
}

/// The window manager but its application.
fn serve(state: &Path, from: &str, pictures: String) -> Result<(), String> {
    let hosts_at = channels::bind(&names::hosts(state), Carries::Frames, Caller::User)?;
    let input = channels::bind(&names::input(state), Carries::Frames, Caller::User)?;
    let drags = channels::bind(&names::drags(state), Carries::Frames, Caller::User)?;
    let bundles = Bundles::new(state, pictures.clone())?;
    // Last of what may fail: from here on the service counts on this program.
    let failed = |why: std::io::Error| format!("the service is not there: {why}");
    let mut service = connect_passing(from, Keeper::User).map_err(failed)?;
    let leave = service.closer().map_err(failed)?;
    let to_service = service.try_clone().map_err(failed)?;

    let (to, events) = mpsc::channel();
    let door = Door(to);
    let stop = Stop::new();
    let mut threads = Threads(Vec::new());

    // The shared window manager.
    let (to_windows, received) = mpsc::channel::<Waking>();
    let wake = |event: fn() -> Waking| Wakes::<App, PinShortcutRequest>::new(&to_windows, event);
    let look = wake(|| Wake::Manager(ManagerEvent::Look));
    let covered = wake(|| Wake::Manager(ManagerEvent::CoversChanged));
    let monitors = wake(|| Wake::Manager(ManagerEvent::MonitorsChanged));
    let frames = wake(|| Wake::Frames);
    let drawn = DrawnFrames::new();
    let ports = SurfacePorts::check_in(&pictures, MANAGER_NAMES.program)
        .map_err(|why| eprintln!("dsl-wm: {why}"))
        .ok();
    let presenter = Arc::new(Presenter::new(ports, drawn.clone(), frames.callback()));
    presenter.on_empty({
        let door = Mutex::new(door.clone());
        Box::new(move |display| {
            let door = door.lock().unwrap_or_else(PoisonError::into_inner);
            door.tell(Event::Own(Own::Empty(display)));
        })
    });
    presenter.on_forget({
        let door = Mutex::new(door.clone());
        Box::new(move |display| {
            let door = door.lock().unwrap_or_else(PoisonError::into_inner);
            door.tell(Event::Own(Own::Forgotten(display)));
        })
    });
    let renderers = Renderers::new(
        OnThisComputer {
            presenter: Arc::clone(&presenter),
            pictures: pictures.clone(),
        },
        {
            let door = Mutex::new(door.clone());
            Arc::new(move || {
                let door = door.lock().unwrap_or_else(PoisonError::into_inner);
                door.tell(Event::Own(Own::GraphicsEnded));
            })
        },
    );
    let covers = Arc::new(Covers::default());
    screens::listen(monitors.callback());
    hosts::listen(
        Box::new(Hosts(hosts_at)),
        own_user(),
        MANAGER_NAMES.program,
        to_windows.clone(),
        Arc::clone(&presenter),
        Arc::clone(&covers),
        stop.clone(),
    )?;
    let (asks, requests) = dsx_protocol::queue::channel();
    let listing = Arc::<Mutex<Vec<i32>>>::default();
    let places = dsx_api::settings::PlacesIn {
        dir: layout::app_windows(state),
        apps: &GUEST.apps,
    };
    threads.start("dsl-wm-windows", {
        let (presenter, stop, drawn) = (Arc::clone(&presenter), stop.clone(), drawn.clone());
        let (listing, listed) = (Arc::clone(&listing), door.clone());
        move || {
            let platform = MacPlatform::new(
                Arc::clone(&presenter),
                asks,
                Box::new(Side(bundles)),
                look.clone(),
                covered.clone(),
                covers,
                Arc::new(places),
            )
            .telling(Box::new(move |windows| {
                *listing.lock().unwrap_or_else(PoisonError::into_inner) = windows;
                listed.tell(Event::Listed);
            }));
            let mut windows = Windows::new(platform);
            let shown = look.clone();
            windows.watch_frames(drawn, move || shown.ring());
            // There is no guest yet, and no settings of the windows but the window manager's own.
            windows.handle(ManagerEvent::Sync(Vec::new()));
            windows.handle(ManagerEvent::AppWindows(AppWindows::default()));
            windows.caption_geometry();
            let stopped = look.clone();
            let _stops = stop.close_on_stop(Closer::new(move || stopped.ring()));
            let wakes = [&look, &covered, &monitors, &frames];
            run_loop(&mut windows, &received, &presenter, &stop, &wakes);
            windows.finish();
        }
    })?;

    let host = Desktop {
        events: to_windows,
        listing,
        presenter,
        guests: HashMap::new(),
        pictures: HashMap::new(),
        renderers,
        service: to_service,
    };
    let mut manager = Manager::new(door.clone(), host, state);
    let told = door.clone();
    screens::follow_desktop(move |screens| {
        // The guests place their menus: this host says where every window is.
        told.tell(Event::Monitors(tasks::told_monitors(screens, false)));
    });
    manager.follow_clipboard();

    let (hand, handed) = dsx_protocol::queue::channel();
    let hears = wm::Hears {
        input,
        drags,
        requests,
        drawn,
        handed: Handed::new(handed),
    };
    // Every thread is the user's here: launchd runs the program as one the user waits for.
    wm::hear(&mut threads, &door, &stop, hears, || {})?;
    threads.start("dsl-wm-service", {
        let shows = Arc::new(Pictures(Mutex::new(door.clone())));
        move || {
            while let Ok(Some((message, file))) = service.receive() {
                match taken(&message, file) {
                    Some(Taken {
                        what,
                        stream,
                        kernel,
                    }) => match what {
                        Calls::Windows => {
                            door.tell(Event::Handed);
                            let _ = hand.send(stream);
                        }
                        Calls::Graphics(kind) => {
                            door.tell(Event::Own(Own::Graphics(kind, stream, kernel)));
                        }
                        Calls::Frames | Calls::Pictures => attend(what, stream, &shows),
                    },
                    None => eprintln!("dsl-wm: the service handed over no connection"),
                }
            }
            door.tell(Event::ServiceGone);
        }
    })?;

    manager.decide(&events);
    // Before anything else: the service starts another for a connection that comes from here on.
    leave.close();
    stop.stop();
    drop(manager);
    for thread in threads.0 {
        let _ = thread.join();
    }
    Ok(())
}

/// Hears of a compositor's pictures at `stream` on a thread of its own, until the compositor ends it.
fn attend(what: Calls, stream: UnixStream, shows: &Arc<Pictures>) {
    let shows = Arc::clone(shows);
    aside("dsl-wm-pictures", move || {
        let ended = if what == Calls::Pictures {
            buffer_link::read_shared(stream, &*shows)
        } else {
            buffer_link::read(Passing::new(stream), &*shows)
        };
        if let Err(why) = ended {
            eprintln!("dsl-wm: a distribution's pictures end: {why}");
        }
    });
}
