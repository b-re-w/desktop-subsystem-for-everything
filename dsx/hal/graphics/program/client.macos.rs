//! The window manager's side of the renderer process on macOS: what it starts it with,
//! and handing it each display's surface.
//!
//! A frame's request is answered with the surface the [`Presenter`] gives for the display (the
//! one its window host shows). A surface the renderer does not hold yet goes to it once, by
//! the window manager's Mach service or by its global ID; each finished frame then reaches the
//! presenter as before, and the window host is told of it.

use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use dsx_protocol::queue::Bell;
use dsx_protocol::renderer::encode_body;
use dsx_protocol::renderer::types::{
    envelope::Body, ForgetDisplay, FramePath, GuestStream, MemoryReport, MemoryRequest, Start,
    Started, Target, TargetRequest,
};
use dsx_window::compositor::frame_display::{holds_no_secure_layer, task_display};
use dsx_window::compositor::surface::Surface;
use dsx_window::wm::present::Presenter;

use crate::launch::CurrentSender;
use crate::names::names;
use crate::supervise::{
    told_kind, DeviceChanges, Given, GuestConnections, Pending, RendererHandler, RendererLink,
    RendererProcessMemory, RendererWanted, TextureBook, QUESTION_TIMEOUT,
};
use crate::GraphicsStreamKind;

/// How long the handover of a surface waits for the renderer's Mach port.
const PORT_WAIT: Duration = Duration::from_millis(500);

/// Writes a line to the window manager's log.
fn log(line: &str) {
    dsx_window::program_names::names().log(line);
}

/// Which of the window manager's displays is which of the renderer's: `None` for one that is gone.
pub type Shows = Box<dyn Fn(u32) -> Option<u32> + Send + Sync>;

/// The connections of a guest's programs that this process takes, for the renderer.
#[derive(Default)]
struct Guest {
    connections: GuestConnections<OwnedFd>,
    /// The way to the renderer that runs.
    sender: CurrentSender,
}

/// The renderer process, as the window manager sees it.
pub struct RendererClient {
    presenter: Arc<Presenter>,
    /// What each renderer is started with.
    start: Start,
    link: Mutex<Option<RendererLink>>,
    book: Mutex<TextureBook<u64>>,
    memory: Pending<MemoryReport>,
    /// Each DeviceState the renderer sent: a change is a GPU reset.
    device_changes: DeviceChanges,
    /// Told of each DeviceState, so the window manager looks at the count then.
    #[allow(clippy::type_complexity)]
    device_changed: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    starts: Mutex<u64>,
    guest: Guest,
    /// Where the renderer numbers the displays itself.
    shows: Option<Shows>,
}

impl RendererClient {
    /// A client whose renderer serves the streams on `sockets` for a guest display of
    /// `display` pixels, and whose frames go to `presenter`.
    pub fn new(
        presenter: Arc<Presenter>,
        sockets: (PathBuf, PathBuf),
        display: (u32, u32),
    ) -> Arc<RendererClient> {
        let start = Start {
            display_width: display.0,
            display_height: display.1,
            command_socket: sockets.0.display().to_string(),
            process_pipe_socket: sockets.1.display().to_string(),
            frames_on_gpu: true,
            ..Start::default()
        };
        let client = RendererClient::made(Arc::clone(&presenter), start, Guest::default(), None);
        let weak: Weak<RendererClient> = Arc::downgrade(&client);
        presenter.on_forget(Box::new(move |display_id| {
            if let Some(client) = weak.upgrade() {
                client.forget(display_id);
            }
        }));
        client
    }

    /// A client whose renderer is given the connections of one guest ([`stream_came`]) and numbers
    /// the displays itself, as `shows` says. `sender` is the launcher's. Whoever has it says which
    /// displays are gone ([`forget`]).
    ///
    /// [`stream_came`]: RendererClient::stream_came
    /// [`forget`]: RendererClient::forget
    pub fn of_guest(
        presenter: Arc<Presenter>,
        sender: CurrentSender,
        shows: Shows,
    ) -> Arc<RendererClient> {
        let start = Start {
            frames_on_gpu: true,
            ..Start::default()
        };
        let guest = Guest {
            connections: GuestConnections::default(),
            sender,
        };
        RendererClient::made(presenter, start, guest, Some(shows))
    }

    fn made(
        presenter: Arc<Presenter>,
        start: Start,
        guest: Guest,
        shows: Option<Shows>,
    ) -> Arc<RendererClient> {
        Arc::new(RendererClient {
            presenter,
            start,
            link: Mutex::new(None),
            book: Mutex::new(TextureBook::new()),
            memory: Pending::new(),
            device_changes: DeviceChanges::new(),
            device_changed: Mutex::new(None),
            starts: Mutex::new(0),
            guest,
            shows,
        })
    }

    /// A program of the guest, or its kernel, connected for `kind`. The connection waits here while no
    /// renderer runs.
    pub fn stream_came(&self, kind: GraphicsStreamKind, stream: OwnedFd) {
        self.guest.connections.came(kind, stream);
        self.give_streams();
    }

    /// Gives the renderer the guest's connections that wait, once it runs.
    fn give_streams(&self) {
        // Held meanwhile, so that they go to the renderer that is here now.
        let link = self.link.lock().unwrap_or_else(|e| e.into_inner());
        let sender = self.guest.sender.lock().unwrap_or_else(|e| e.into_inner());
        let (Some(_), Some(sender)) = (&*link, &*sender) else {
            return;
        };
        self.guest.connections.give(|held| {
            let told = encode_body(Body::GuestStream(GuestStream {
                kind: told_kind(held.kind) as i32,
                stream: held.stream,
                handle: 0,
            }));
            sender.send_with_fds(&told, &[held.handle.as_fd()]).is_ok()
        });
    }

    /// Lets go of the guest's connections that wait for a renderer: none can run, and whoever
    /// waits for an answer on one hears of it by its end.
    pub fn forget_streams(&self) {
        self.guest.connections.forget();
    }

    /// A count that changes each time the renderer finds its GPU device lost or makes it
    /// again: the window manager takes any change as a GPU reset, the moment the renderer
    /// finds it.
    pub fn device_changes(&self) -> u64 {
        self.device_changes.count()
    }

    /// Tells `changed` each time the renderer says what became of its GPU device, so the
    /// window manager reads [`RendererClient::device_changes`] then rather than on a timer.
    pub fn on_device_change(&self, changed: Arc<dyn Fn() + Send + Sync>) {
        *self
            .device_changed
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(changed);
    }

    /// How many renderers have started.
    pub fn starts(&self) -> u64 {
        *self.starts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The process ID of the renderer running now.
    pub fn renderer_process_id(&self) -> Option<u32> {
        self.link
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(RendererLink::process_id)
    }

    /// What the renderer running now holds; `None` when none runs or it does not answer.
    pub fn memory(&self) -> Option<RendererProcessMemory> {
        let link = self
            .link
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()?;
        let request = self.memory.begin();
        if !link.send(Body::MemoryRequest(MemoryRequest {
            request,
            give_back: false,
        })) {
            return None;
        }
        self.memory
            .wait(request, QUESTION_TIMEOUT)
            .map(|report| RendererProcessMemory::from_report(&report))
    }

    /// The renderer's display `display_id` is shown no more.
    pub fn forget(&self, display_id: u32) {
        self.book
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .withdraw(display_id);
        let link = self.link.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(link) = link {
            link.send(Body::ForgetDisplay(ForgetDisplay { display_id }));
        }
    }

    /// The window manager's display for the renderer's `display_id`.
    fn shown(&self, display_id: u32) -> Option<u32> {
        let display = task_display(display_id);
        (self.shows.as_ref()).map_or(Some(display), |shows| shows(display))
    }

    fn answer(&self, request: TargetRequest, link: &RendererLink) {
        let open = holds_no_secure_layer(request.display_id);
        let size = (request.width, request.height);
        let (raw, serial) = self
            .shown(request.display_id)
            .map_or((std::ptr::null_mut(), 0), |display| {
                self.presenter.target_of(display, open, size, request.exact)
            });
        let handle = (!raw.is_null()).then_some(serial);
        // The display the frame came on also says whether it holds a secure layer; the surfaces
        // a display was given are its task's whichever it says.
        let display = task_display(request.display_id);
        let given = self.book.lock().unwrap_or_else(|e| e.into_inner()).give(
            display,
            handle,
            &request.held_textures,
        );
        let mut target = Target {
            request: request.request,
            drop: true,
            width: request.width,
            height: request.height,
            ..Target::default()
        };
        match given {
            Given::Drop => {}
            Given::Same(texture_id) => {
                target.drop = false;
                target.texture_id = texture_id;
            }
            Given::New(texture_id) => {
                target.drop = false;
                target.texture_id = texture_id;
                // By Mach port where the window manager has its service, else by global ID.
                // SAFETY: `raw` is the non-null IOSurfaceRef the presenter just gave for this
                // display, which stays valid until the display gets another surface or is no
                // longer shown, neither of which happens during this call.
                let sent = self.presenter.ports().is_some_and(|ports| unsafe {
                    ports.send_raw(link.process_id(), texture_id, raw, PORT_WAIT)
                });
                if !sent {
                    // SAFETY: as above.
                    target.handle = u64::from(unsafe { Surface::id_of(raw) });
                }
            }
        }
        link.send(Body::Target(target));
    }
}

/// The renderer runs while a program of the guest is connected to it, and no longer.
impl RendererWanted for RendererClient {
    fn wanted(&self) -> bool {
        self.guest.connections.any()
    }

    fn changes_at(&self) -> Option<Instant> {
        None
    }

    fn ring_on_want_change(&self, bell: &Bell) {
        self.guest.connections.ring_on_change(bell);
    }

    fn settle(&self) {}
}

impl RendererHandler for RendererClient {
    fn start(&self) -> Start {
        self.start.clone()
    }

    fn connected(&self, started: &Started, link: &RendererLink) {
        for note in &started.notes {
            log(&format!("graphics: {note}"));
        }
        let path = match FramePath::try_from(started.frame_path) {
            Ok(FramePath::Gpu) => "frames go to the windows on the GPU",
            Ok(FramePath::ReadBack) => {
                "this renderer reads frames back to memory; they still reach the windows, at a \
                 higher cost"
            }
            _ => "it shows no frames",
        };
        self.book.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut starts = self.starts.lock().unwrap_or_else(|e| e.into_inner());
        log(&format!(
            "graphics: the renderer ({}, pid {}) is {}; {path}",
            names().program,
            link.process_id(),
            if *starts > 0 {
                "running again"
            } else {
                "running"
            }
        ));
        *starts += 1;
        *self.link.lock().unwrap_or_else(|e| e.into_inner()) = Some(link.clone());
        self.give_streams();
    }

    fn message(&self, body: Body, link: &RendererLink) {
        match body {
            Body::TargetRequest(request) => self.answer(request, link),
            Body::FrameDone(done) => {
                let current = self
                    .book
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .texture_of(done.display_id);
                if let (true, Some(display)) = (
                    current == Some(done.texture_id),
                    self.shown(done.display_id),
                ) {
                    (self.presenter).frame_of(display, (done.width, done.height));
                }
            }
            Body::GuestStreamTaken(taken) => self.guest.connections.taken(taken.stream),
            Body::GuestStreamEnded(ended) => self.guest.connections.ended(ended.stream),
            Body::MemoryReport(report) => self.memory.complete(report.request, report),
            Body::DeviceState(state) => {
                // The manager looks at this at once and takes the change as a GPU reset.
                let line = self.device_changes.told(&state);
                log(&format!("graphics: {line}"));
                let changed = self
                    .device_changed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if let Some(changed) = changed {
                    changed();
                }
            }
            Body::RendererLog(line) => {
                let severity = char::from_u32(line.severity).unwrap_or('E');
                log(&format!("graphics renderer {severity}: {}", line.message));
            }
            Body::Note(line) => log(&format!("graphics: {}", line.text)),
            _ => {}
        }
    }

    fn disconnected(&self) {
        *self.link.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *(self.guest.sender.lock()).unwrap_or_else(|e| e.into_inner()) = None;
        self.guest.connections.renderer_ended();
    }

    fn log(&self, line: &str) {
        log(&format!("graphics: {line}"));
    }
}
