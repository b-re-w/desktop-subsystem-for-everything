//! DSL's window manager: the guests' windows as windows of the user's desktop, on a host where each app's
//! windows are another program's.
//!
//! The service hands it each distribution's connection. What a guest says of its windows goes to the
//! shared window manager ([`super::tasks`]), whose window programs have the windows, and what the user
//! does in them goes back. What is copied and dragged goes between the desktop and the guests
//! here. How the desktop is reached, and how the apps' pictures come to their windows, is each
//! host's ([`Host`]).
//!
//! One thread decides everything; the others wait for one thing each and tell it. The program
//! runs while a distribution has a window to show or may have one, and no longer.

use std::collections::HashMap;
use std::io::{self, Cursor, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{
    clip_read::What, drag_step::Step, ClipFile, ClipKind, ClipOffer, ClipRead, DragAction,
    DragOver, DragStep, Monitors,
};
use dsx_guest_windows::{decode, encode};
use dsx_hal::clipboard_formats::{HostFormat, MOST_BYTES};
use dsx_hal::clipboard_window::{file_list, ClipboardWindow, UserClipboard};
use dsx_process::link_listener::LinkListener;
use dsx_protocol::queue::Receiver;
use dsx_transport::accept_wait::accept_until_stopped;
use dsx_transport::Stop;
use dsx_window::compositor::resize_queue::{next_batch, DrawnFrames, ResizeQueue};
use dsx_window::input::seat_keys::SeatInput;
use dsx_window::input::{InputEvent, PointerAction, PointerEvent};
use dsx_window::tasks::TaskRequest;
use dsx_window::window_words::{PointerLook, WindowWord};

use super::clips::{self, ClipReader, Clips, Gives, HostRead, Offer};
use super::drag::{Drag, Place, Told};
use super::drags::{answer, Content, PATIENCE};
use super::guests::{self, Guest, GuestEvent};
use super::handed::Handed;
use super::input_link;
use super::paths::Paths;
use super::tasks::{self, Change, Tasks};
use crate::looking::{Counted, Looking};

/// The key that gives a drag up, as evdev numbers it.
const ESCAPE: u32 = 1;

/// What the user's clipboard holds that a guest can paste. Only what it is: each format is read
/// when a guest pastes it.
#[derive(Debug, Default)]
pub struct Holds {
    formats: Vec<HostFormat>,
    files: Vec<PathBuf>,
}

impl Holds {
    fn of(clipboard: &UserClipboard, formats: Vec<HostFormat>) -> Holds {
        let files = if formats.contains(&HostFormat::Files) {
            clipboard.files()
        } else {
            Vec::new()
        };
        Holds { formats, files }
    }

    /// The names the guests know it by.
    fn names(&self) -> Vec<String> {
        (self.formats.iter())
            .filter(|format| **format != HostFormat::Files || !self.files.is_empty())
            .flat_map(|format| format.names())
            .map(|name| (*name).to_owned())
            .collect()
    }
}

/// What a program that has an app's windows says of the drags over and out of them.
pub enum FromProgram {
    /// It connected, and is told what it asks for here.
    Came(dsx_protocol::queue::Sender<Body>),
    Said(Body),
    Gone,
}

/// A drag of a guest's app that left its windows: the desktop has the pointer.
struct Out {
    /// The connection of the program whose window it left.
    link: u32,
    /// The host's number of what is dragged.
    offer: u32,
}

pub enum Event<O> {
    /// The service handed a compositor's connection over, or will hand nothing over any more.
    Handed,
    ServiceGone,
    /// What only this host has.
    Own(O),
    /// The first window of a kernel's distributions opened, or the last one is gone.
    Open(String, bool),
    Guest(GuestEvent),
    /// The window manager's list of windows changed.
    Listed,
    Requests(Vec<TaskRequest>),
    Input(InputEvent),
    Monitors(Monitors),
    /// The user copied something, or what a guest held is gone and this is there again.
    Copied(Holds),
    Drags(u32, FromProgram),
}

/// The way to the thread that decides.
pub struct Door<O>(pub mpsc::Sender<Event<O>>);

impl<O> Clone for Door<O> {
    fn clone(&self) -> Self {
        Door(self.0.clone())
    }
}

impl<O> Door<O> {
    pub fn tell(&self, event: Event<O>) {
        // Nobody hears it once the program ends.
        let _ = self.0.send(event);
    }
}

/// The way of the guests' threads in, which share it.
struct Ear<O>(Mutex<Door<O>>);

impl<O: Send + 'static> guests::Hears for Ear<O> {
    fn hear(&self, event: GuestEvent) {
        let door = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        door.tell(Event::Guest(event));
    }
}

/// The desktop, and the way of the apps' pictures to it. Every call is the deciding thread's.
pub trait Host {
    /// What it hears of beside the rest.
    type Own: Send + 'static;

    /// Something of its own came. Whether it is of an app, which this program is there for then.
    fn hear(&mut self, own: Self::Own, tasks: &Tasks) -> bool;

    /// For the shared window manager.
    fn change(&self, change: Change);
    fn word(&self, number: i32, word: WindowWord);

    /// The windows that are open.
    fn shown(&self) -> Vec<i32>;

    /// The window of a guest's app under the pointer, whose move is `moved`, and the place in it.
    fn under_pointer(&self, moved: &PointerEvent) -> Option<(i32, (i32, i32))>;

    fn guest_up(&mut self, guest: &Guest);
    fn guest_gone(&mut self, guest: u32);

    /// A guest said this. Gives it back when it is not about the apps' pictures.
    fn said(&mut self, guest: u32, body: Body, tasks: &Tasks) -> Option<Body>;

    /// The window of `display` takes frames, or is no more.
    fn opened(&mut self, display: u32, tasks: &Tasks);
    fn ended(&mut self, display: u32);

    /// The windows, or how high their title bars are, may be others now.
    fn windows_changed(&self, tasks: &Tasks);

    /// The window `number` is of the program `program` of `distribution`.
    fn mark_program(&mut self, number: i32, distribution: &str, program: u32);

    /// Whether an app needs this program although it has no window.
    fn is_used(&self) -> bool;

    /// Tells the service that a window of `kernel`'s distributions is open, or none any more. A
    /// service that is gone has no guest left to keep.
    fn say_open(&mut self, kernel: &str, is_open: bool);
}

/// How many forms the desktop's programs may ask for `format` in, once each.
#[cfg(windows)]
fn forms(format: HostFormat) -> usize {
    dsx_hal::clipboard_window::given_as(format).len()
}
#[cfg(not(windows))]
fn forms(format: HostFormat) -> usize {
    dsx_hal::clipboard_window::given_as(format)
}

pub struct Manager<H: Host> {
    door: Door<H::Own>,
    pub host: H,
    tasks: Tasks,
    peers: HashMap<u32, Guest>,
    clips: Clips,
    gives: Gives,
    clipboard: Option<ClipboardWindow>,
    /// Counts what was copied, so that a clip that is still on its way does not replace a newer.
    copied: Arc<AtomicU32>,
    /// Held by whoever changes the clipboard, from the look at that count on.
    copying: Arc<Mutex<()>>,
    paths: Paths,
    drag: Option<Drag>,
    /// The programs that said something of a drag.
    programs_of_drags: HashMap<u32, dsx_protocol::queue::Sender<Body>>,
    /// Where the drag is over a window: the program that has it, and its number of the drag.
    dragged_at: Option<(u32, u32)>,
    /// What another program of the desktop drags.
    content: Option<Arc<Content>>,
    out: Option<Out>,
    /// A press left this window, and its program waits to hear whether an app drags.
    asks_drag: Option<(u32, i32)>,
    /// The window a button is down in, and how each window's pointer looks.
    pressed: Option<i32>,
    looks: HashMap<i32, PointerLook>,
    /// The connections that were handed over and have not said who they are.
    waiting: usize,
    /// One was handed over since the start.
    came: bool,
    service_gone: bool,
}

/// The threads this program waits for at its end.
pub struct Threads(pub Vec<JoinHandle<()>>);

impl Threads {
    pub fn start(
        &mut self,
        name: &str,
        work: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(work)
            .map_err(|why| format!("{name}: {why}"))?;
        self.0.push(thread);
        Ok(())
    }
}

/// What the window manager listens to on every host.
pub struct Hears {
    pub input: LinkListener,
    pub drags: LinkListener,
    /// What the shared window manager asks of the guests, and the frames the sizes of a drag wait for.
    pub requests: Receiver<TaskRequest>,
    pub drawn: DrawnFrames,
    /// The connections of the compositors, as the service hands them over.
    pub handed: Handed,
}

/// Starts the threads that hear it, until `stop`. `hurry` is called on each that the user waits for.
pub fn hear<O: Send + 'static>(
    threads: &mut Threads,
    door: &Door<O>,
    stop: &Stop,
    hears: Hears,
    hurry: fn(),
) -> Result<(), String> {
    let Hears {
        input,
        drags,
        requests,
        drawn,
        mut handed,
    } = hears;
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
        move || serve_input(input, &stop, &door, hurry)
    })?;
    threads.start("dsl-wm-drags", {
        let (door, stop) = (door.clone(), stop.clone());
        move || serve_drags(drags, &stop, &door)
    })?;
    let (door, stop) = (door.clone(), stop.clone());
    threads.start("dsl-wm-guests", move || {
        let opens = Mutex::new(door.clone());
        let looking = Looking::telling(move |kernel, open| {
            let door = opens.lock().unwrap_or_else(PoisonError::into_inner);
            door.tell(Event::Open(kernel.to_owned(), open));
        });
        let hears: Arc<dyn guests::Hears> = Arc::new(Counted {
            looking: Arc::new(looking),
            shows: Ear(Mutex::new(door)),
        });
        guests::serve(&mut handed, &stop, &hears);
    })
}

/// Runs `work` on a thread nobody waits for. False, and said, when there is no more room for one.
pub fn aside(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
    let started = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work);
    if let Err(why) = &started {
        eprintln!("dsl-wm: {name}: {why}");
    }
    started.is_ok()
}

/// Takes what the user does in the windows from the apps' window programs.
fn serve_input<O: Send + 'static>(
    mut listener: LinkListener,
    stop: &Stop,
    door: &Door<O>,
    hurry: fn(),
) {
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
                hurry();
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

/// Hears of the drags over the windows and out of them from the apps' window programs.
fn serve_drags<O: Send + 'static>(mut listener: LinkListener, stop: &Stop, door: &Door<O>) {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let ended = accept_until_stopped(
        &mut listener,
        stop,
        |why| eprintln!("dsl-wm: nothing is heard of a drag: {why}"),
        |mut connection, hold| {
            let (door, stop) = (door.clone(), stop.clone());
            aside("dsl-wm-drags", move || {
                let _hold = hold;
                let (Some(mut sender), Ok(closer)) =
                    (connection.try_clone_sender(), connection.closer())
                else {
                    return;
                };
                let _closing = stop.close_on_stop(closer.clone());
                let (link, queued) = dsx_protocol::queue::channel::<Body>();
                // A program that takes nothing holds up nobody but this.
                let writes = aside("dsl-wm-drags-tell", move || {
                    while let Ok(body) = queued.recv() {
                        if sender.send(&encode(body)).is_err() {
                            break;
                        }
                    }
                    closer.close();
                });
                if !writes {
                    return;
                }
                let id = NEXT.fetch_add(1, Ordering::Relaxed);
                door.tell(Event::Drags(id, FromProgram::Came(link)));
                while let Ok(frame) = connection.recv(None) {
                    match decode(&frame) {
                        Ok(body) => door.tell(Event::Drags(id, FromProgram::Said(body))),
                        Err(why) => {
                            eprintln!("dsl-wm: a drag is not understood: {why}");
                            break;
                        }
                    }
                }
                door.tell(Event::Drags(id, FromProgram::Gone));
            });
        },
    );
    if let Err(why) = ended {
        eprintln!("dsl-wm: no more drags are heard of: {why}");
    }
}

/// All that `content` gives, unless it is more than crosses.
fn whole(content: impl Read) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    // One byte more than may cross, which says that it is too long.
    (content.take(MOST_BYTES as u64 + 1).read_to_end(&mut bytes)).map_err(|why| why.to_string())?;
    if bytes.len() > MOST_BYTES {
        return Err("it is too long".to_owned());
    }
    Ok(bytes)
}

/// What an app's offer is to the desktop's programs: the format whose content goes on the clipboard
/// at once, so that it stays when the app closes, and those that are made when they are pasted.
/// Files are there by their paths, and need neither.
fn split(offered: &[String], has_files: bool) -> (Option<HostFormat>, Vec<HostFormat>) {
    let mut formats = HostFormat::ALL.to_vec();
    formats.retain(|format| *format != HostFormat::Files && format.offered(offered).is_some());
    let now = [HostFormat::Text, HostFormat::Picture].into_iter();
    let now = now
        .filter(|_| !has_files)
        .find(|format| formats.contains(format));
    formats.retain(|format| Some(*format) != now);
    (now, formats)
}

impl<H: Host> Manager<H> {
    /// One without a guest yet, for the state `state`.
    pub fn new(door: Door<H::Own>, host: H, state: &std::path::Path) -> Manager<H> {
        Manager {
            door,
            host,
            tasks: Tasks::default(),
            peers: HashMap::new(),
            clips: Clips::reaching(Paths::new(state)),
            gives: Gives::default(),
            clipboard: None,
            copied: Arc::default(),
            copying: Arc::default(),
            paths: Paths::new(state),
            drag: None,
            programs_of_drags: HashMap::new(),
            dragged_at: None,
            content: None,
            out: None,
            asks_drag: None,
            pressed: None,
            looks: HashMap::new(),
            waiting: 0,
            came: false,
            service_gone: false,
        }
    }

    /// Decides until nothing is left to show.
    pub fn decide(&mut self, events: &mpsc::Receiver<Event<H::Own>>) {
        while !self.is_done() {
            match events.recv() {
                Ok(event) => self.hear(event),
                Err(_) => break,
            }
        }
    }

    /// Whether nothing is left to show, and nothing may come.
    fn is_done(&self) -> bool {
        let ended = self.peers.is_empty() && self.waiting == 0;
        let used = !self.shown().is_empty() || self.host.is_used();
        ended && (self.came || self.service_gone) && !used
    }

    /// The windows that are open.
    fn shown(&self) -> Vec<i32> {
        self.host.shown()
    }

    pub fn follow_clipboard(&mut self) {
        match ClipboardWindow::open_formats("DslClipboard", "dsl-wm-clipboard") {
            Ok((window, changes)) => {
                let clipboard = window.clipboard();
                self.clipboard = Some(window);
                let door = self.door.clone();
                aside("dsl-wm-copied", move || {
                    while let Ok(formats) = changes.recv() {
                        door.tell(Event::Copied(Holds::of(&clipboard, formats)));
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
        let (clipboard, door) = (window.clipboard(), self.door.clone());
        let (copied, copying) = (Arc::clone(&self.copied), Arc::clone(&self.copying));
        let now = copied.load(Ordering::Relaxed);
        aside("dsl-wm-clip-look", move || {
            let _turn = copying.lock().unwrap_or_else(PoisonError::into_inner);
            if copied.load(Ordering::Relaxed) != now {
                return;
            }
            // Of what a guest copied only that stays which the clipboard has already.
            if let Err(why) = clipboard.end_offer() {
                eprintln!("dsl-wm: what was copied before stays on the clipboard: {why}");
            }
            let there = Holds::of(&clipboard, clipboard.formats());
            if copied.load(Ordering::Relaxed) == now {
                door.tell(Event::Copied(there));
            }
        });
    }

    fn hear(&mut self, event: Event<H::Own>) {
        match event {
            Event::Handed => {
                self.came = true;
                self.waiting += 1;
            }
            Event::Own(own) => self.came |= self.host.hear(own, &self.tasks),
            Event::ServiceGone => {
                // The kernels end with the service, and every distribution on them.
                self.service_gone = true;
                for peer in self.peers.values() {
                    peer.close();
                }
            }
            Event::Open(kernel, is_open) => {
                // A service that is gone has no guest left to keep.
                self.host.say_open(&kernel, is_open);
            }
            Event::Guest(GuestEvent::Refused) => self.waiting = self.waiting.saturating_sub(1),
            Event::Guest(GuestEvent::Up(guest)) => {
                self.waiting = self.waiting.saturating_sub(1);
                self.guest_up(guest);
            }
            Event::Guest(GuestEvent::Said(guest, body)) => self.said(guest, body),
            Event::Guest(GuestEvent::Gone(guest)) => self.guest_gone(guest),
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
                (self.clips).host_offers(ClipKind::Clipboard, there.names(), there.files);
            }
            Event::Drags(link, FromProgram::Came(program)) => {
                self.programs_of_drags.insert(link, program);
            }
            Event::Drags(link, FromProgram::Said(body)) => self.dragged(link, body),
            Event::Drags(link, FromProgram::Gone) => {
                self.programs_of_drags.remove(&link);
                self.asks_drag = self.asks_drag.filter(|(asks, _)| *asks != link);
                if self.out.as_ref().is_some_and(|out| out.link == link) {
                    self.out_ended(DragAction::None);
                }
                if self.dragged_at.is_some_and(|(at, _)| at == link) {
                    self.drag_left();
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
        self.host.guest_up(&guest);
        self.clips.guest_up(guest.clone());
        self.peers.insert(id, guest);
        let done = self.tasks.guest_up(id, &distribution, Instant::now());
        self.carry_out(done);
    }

    fn guest_gone(&mut self, guest: u32) {
        let done = self.tasks.guest_gone(guest);
        self.carry_out(done);
        self.peers.remove(&guest);
        self.host.guest_gone(guest);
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
            peer.tell(body);
        }
    }

    fn said(&mut self, guest: u32, body: Body) {
        let Some(body) = self.host.said(guest, body, &self.tasks) else {
            return;
        };
        match body {
            Body::ClipOffer(offer) => self.guest_copies(guest, offer),
            Body::ClipRead(read) => self.guest_pastes(guest, read),
            Body::ClipData(data) => self.clips.guest_gives(guest, data),
            Body::DragStep(DragStep { offer_id, step }) => {
                if let Some((drag, step)) = self.drag.as_mut().zip(step) {
                    if let (Step::Accepts(action), true) = (step, drag.is_at(guest, offer_id)) {
                        self.tell_window(Step::Accepts(action));
                        return;
                    }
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

    /// Says which program a guest's window is of, for a notice about it.
    fn mark_program(&mut self, guest: u32, id: Option<i32>, program: u32) {
        let number = id.and_then(|id| self.tasks.number(guest, id));
        if let (Some(number), Some(peer), true) = (number, self.peers.get(&guest), program != 0) {
            self.host.mark_program(number, &peer.distribution, program);
        }
    }

    fn carry_out(&mut self, done: Vec<tasks::Do>) {
        let changed = !done.is_empty();
        for one in done {
            match one {
                tasks::Do::Change(change) => {
                    self.host.change(change);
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
                tasks::Do::Opened(display) => self.host.opened(display, &self.tasks),
                tasks::Do::Ended(display) => {
                    self.looks.remove(&(display as i32));
                    self.host.ended(display);
                }
            }
        }
        if changed {
            self.host.windows_changed(&self.tasks);
        }
    }

    fn word(&self, number: i32, word: WindowWord) {
        self.host.word(number, word);
    }

    fn input(&mut self, event: InputEvent) {
        if let InputEvent::Pointer(pointer) = &event {
            match pointer.action {
                PointerAction::Down => self.pressed = Some(pointer.task_id),
                // The desktop took the pointer for the app's own drag, which goes on.
                PointerAction::Cancel if self.out.is_some() => return,
                PointerAction::Up | PointerAction::Cancel => {
                    self.pressed = None;
                    self.answer_ask(None);
                }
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
        if self.out.is_some() || self.content.is_some() {
            // It is the desktop's, which says where it is.
            return matches!(event, InputEvent::Pointer(_));
        }
        let told = match event {
            InputEvent::Pointer(pointer) => match pointer.action {
                PointerAction::Up => drag.let_go(),
                PointerAction::Cancel => drag.cancelled(),
                PointerAction::Move | PointerAction::HoverMove => {
                    let place = self
                        .host
                        .under_pointer(pointer)
                        .and_then(|(number, (x, y))| {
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
            self.end_content();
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
                self.put_on_clipboard(guest, number, &offer, now);
            }
            clips::Do::Offer(ClipKind::Drag, _, offer) => {
                let Some(holder) = self.clips.holder(ClipKind::Drag) else {
                    return;
                };
                if let Some(before) = &mut self.drag {
                    let told = before.cancelled();
                    self.drag_tells(told);
                }
                self.end_content();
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
                // The press may have left the window before the app knew that it is a drag.
                self.answer_ask(Some(from));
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
    fn put_on_clipboard(&mut self, guest: u32, number: u32, offer: &Offer, now: u32) {
        let Some(window) = &self.clipboard else {
            return;
        };
        let clipboard = window.clipboard();
        let files = self.on_host(guest, offer);
        let (first, later) = split(&offer.mime_types, !files.is_empty());
        if files.is_empty() && first.is_none() && later.is_empty() {
            return;
        }
        let mut reader = |format: HostFormat| {
            let name = format.offered(&offer.mime_types)?;
            let asked = What::MimeType(name.to_owned());
            (self.clips).host_reads(ClipKind::Clipboard, number, asked)
        };
        let first = first.and_then(|format| Some((format, reader(format)?)));
        // One for each form a program may ask for it in.
        let readers: Vec<(HostFormat, ClipReader)> = (later.iter())
            .flat_map(|format| (0..forms(*format)).map(|_| *format))
            .filter_map(|format| Some((format, reader(format)?.within(PATIENCE))))
            .collect();
        let (copied, copying) = (Arc::clone(&self.copied), Arc::clone(&self.copying));
        aside("dsl-wm-clip-take", move || {
            let mut there = Vec::new();
            if !files.is_empty() {
                there.push((HostFormat::Files, file_list(&files)));
            }
            let read = first.map(|(format, content)| Ok((format, whole(content)?)));
            let put = read.transpose().and_then(|first| {
                there.extend(first);
                let _turn = copying.lock().unwrap_or_else(PoisonError::into_inner);
                if copied.load(Ordering::Relaxed) != now {
                    return Ok(());
                }
                let readers = Mutex::new(readers);
                let render = move |format: HostFormat| {
                    let mut readers = readers.lock().unwrap_or_else(PoisonError::into_inner);
                    let at = readers.iter().position(|(of, _)| *of == format)?;
                    let (_, reader) = readers.swap_remove(at);
                    (whole(reader))
                        .map_err(|why| eprintln!("dsl-wm: nothing is pasted: {why}"))
                        .ok()
                };
                clipboard.offer(&there, &later, Box::new(render))
            });
            if let Err(why) = put {
                eprintln!("dsl-wm: what was copied in a distribution stays there: {why}");
            }
        });
    }

    /// Where the desktop's programs find the files of what an app of `guest` offers.
    fn on_host(&self, guest: u32, offer: &Offer) -> Vec<String> {
        let Some(peer) = self.peers.get(&guest) else {
            return Vec::new();
        };
        let files = (self.paths).on_host(&peer.distribution, &offer.files);
        files.into_iter().flatten().collect()
    }

    fn guest_pastes(&mut self, guest: u32, read: ClipRead) {
        if self.gives.goes_on(guest, &read) {
            return;
        }
        let of_drag = read.kind == ClipKind::Drag as i32;
        let clips::Do::Read { guest, read, what } = self.clips.guest_reads(guest, read) else {
            return;
        };
        let Some(reader) = self.peers.get(&guest).cloned() else {
            return;
        };
        let name = match what {
            HostRead::File(path) => {
                return self.gives.start(reader, &read, move || clips::open(&path))
            }
            HostRead::Format(name) => name,
        };
        let content = self.content.clone().filter(|_| of_drag);
        let clipboard = self.clipboard.as_ref().map(ClipboardWindow::clipboard);
        self.gives.start(reader, &read, move || {
            let bytes = HostFormat::of(&name).and_then(|format| match (of_drag, content) {
                (true, content) => content?.read(format),
                (false, _) => clipboard?.read_as(format),
            });
            (bytes.map(Cursor::new)).ok_or_else(|| io::Error::other("it is not there any more"))
        });
    }

    fn tell_program(&self, link: u32, body: Body) {
        if let Some(program) = self.programs_of_drags.get(&link) {
            let _ = program.send(body);
        }
    }

    /// Tells the program whose window the drag is over.
    fn tell_window(&self, step: Step) {
        if let Some((link, offer_id)) = self.dragged_at {
            let step = Some(step);
            self.tell_program(link, Body::DragStep(DragStep { offer_id, step }));
        }
    }

    /// A program that has an app's windows says something of a drag.
    fn dragged(&mut self, link: u32, body: Body) {
        match body {
            // It asks whether an app drags out of its window.
            Body::DragStep(DragStep {
                offer_id: 0,
                step: Some(Step::Over(over)),
            }) => {
                self.asks_drag = Some((link, over.window_id));
                let drags = self.drag.is_some() && self.content.is_none() && self.out.is_none();
                if drags {
                    self.answer_ask(self.pressed);
                } else if self.pressed != Some(over.window_id) {
                    self.answer_ask(None);
                }
            }
            Body::DragStep(DragStep {
                offer_id: 0,
                step: Some(Step::Finished(action)),
            }) if self.out.as_ref().is_some_and(|out| out.link == link) => {
                self.out_ended(DragAction::try_from(action).unwrap_or_default());
            }
            Body::ClipRead(read) => self.program_reads(link, read),
            Body::ClipOffer(offer) => self.drag_came(link, offer),
            Body::DragStep(DragStep {
                offer_id,
                step: Some(step),
            }) if self.dragged_at == Some((link, offer_id)) => match step {
                Step::Over(over) => self.drag_over(&over),
                Step::Left(_) => self.drag_left(),
                Step::Dropped(_) => {
                    if let Some(content) = &self.content {
                        content.is_over();
                    }
                    let told = self.drag.as_mut().map(Drag::let_go).unwrap_or_default();
                    self.drag_tells(told);
                    // The program waits for this, so that what follows comes after it.
                    self.tell_window(Step::Dropped(true));
                    self.dragged_at = None;
                }
                Step::Accepts(_) | Step::Finished(_) => {}
            },
            Body::ClipData(data) if self.dragged_at.is_some_and(|(at, _)| at == link) => {
                if let Some(content) = &self.content {
                    content.add(&data);
                }
            }
            _ => {}
        }
    }

    /// Answers the program whose window a press left: an app drags out of `from`, or none does.
    fn answer_ask(&mut self, from: Option<i32>) {
        let Some((link, window)) = self.asks_drag.take() else {
            return;
        };
        let mut answer = ClipOffer {
            kind: ClipKind::Drag as i32,
            ..ClipOffer::default()
        };
        let holder = self.clips.holder(ClipKind::Drag);
        let held = (self.clips.held(ClipKind::Drag)).map(|(number, offer)| (number, offer.clone()));
        if let (true, Some((guest, _)), Some((number, offer))) =
            (from == Some(window), holder, held)
        {
            let file = |path| ClipFile {
                path,
                ..ClipFile::default()
            };
            answer.files = (self.on_host(guest, &offer).into_iter())
                .map(file)
                .collect();
            answer.mime_types = (HostFormat::ALL.into_iter())
                .filter(|format| *format != HostFormat::Files)
                .filter_map(|format| format.offered(&offer.mime_types))
                .map(str::to_owned)
                .collect();
            if !answer.files.is_empty() || !answer.mime_types.is_empty() {
                self.out = Some(Out {
                    link,
                    offer: number,
                });
            }
        }
        self.tell_program(link, Body::ClipOffer(answer));
        if self.out.is_some() {
            // The app it was over last hears that it left, wherever it goes from here.
            let told = self.drag.as_mut().map(|drag| drag.moved(None, |_| None));
            self.drag_tells(told.unwrap_or_default());
        }
    }

    /// Another program of the desktop wants a part of what an app drags.
    fn program_reads(&mut self, link: u32, read: ClipRead) {
        let request = read.request_id;
        let offer = (self.out.as_ref()).filter(|out| out.link == link);
        let reader = offer
            .map(|out| out.offer)
            .zip(read.what)
            .and_then(|(number, what)| (self.clips).host_reads(ClipKind::Drag, number, what));
        let Some(program) = self.programs_of_drags.get(&link).cloned() else {
            return;
        };
        aside("dsl-wm-drag-give", move || {
            let content = reader.and_then(|reader| whole(reader.within(PATIENCE)).ok());
            answer(request, content, |body| {
                let _ = program.send(body);
            });
        });
    }

    /// A drag came over a window of the program `link`.
    fn drag_came(&mut self, link: u32, offer: ClipOffer) {
        self.dragged_at = Some((link, offer.offer_id));
        if self.out.is_some() {
            // An app's own, which went around outside.
            return;
        }
        if let Some(before) = &mut self.drag {
            let told = before.cancelled();
            self.drag_tells(told);
        }
        let holds = Holds {
            formats: (HostFormat::ALL.into_iter())
                .filter(|format| format.offered(&offer.mime_types).is_some())
                .collect(),
            files: (offer.files.into_iter())
                .map(|file| PathBuf::from(file.path))
                .collect(),
        };
        let names = holds.names();
        if names.is_empty() {
            return;
        }
        self.clips.host_offers(ClipKind::Drag, names, holds.files);
        self.content = Some(Arc::default());
        self.drag = Some(Drag::begun(Drag::HOSTS).that_copies());
    }

    fn drag_over(&mut self, over: &DragOver) {
        let place = self
            .tasks
            .place(over.window_id)
            .map(|(guest, id, band)| (guest, id, (over.x, over.y - band as f32)));
        let Some(drag) = &mut self.drag else {
            return;
        };
        let clips = &self.clips;
        let told = drag.moved(place, |guest| clips.show(ClipKind::Drag, guest));
        // Over its own distribution the app and its compositor know what a drop does, and say so
        // to nobody.
        let at_home = drag.is_at_home();
        self.drag_tells(told);
        if at_home {
            self.tell_window(Step::Accepts(DragAction::Copy as i32));
        }
    }

    /// Nothing more comes of what another program dragged. Who reads what came goes on.
    fn end_content(&mut self) {
        if let Some(content) = self.content.take() {
            content.is_over();
        }
    }

    /// The drag is over no window of a guest any more.
    fn drag_left(&mut self) {
        self.dragged_at = None;
        let Some(drag) = &mut self.drag else {
            return;
        };
        if self.out.is_some() {
            let told = drag.moved(None, |_| None);
            return self.drag_tells(told);
        }
        // It goes on over other programs, so nobody hears of an end.
        let mut told = drag.cancelled();
        told.retain(|(_, _, step)| !matches!(step, Step::Finished(_)));
        self.drag_tells(told);
    }

    /// The drag that left an app's windows ended there, and this was done with it.
    fn out_ended(&mut self, action: DragAction) {
        self.out = None;
        self.pressed = None;
        let ended = self.drag.as_mut().map(|drag| drag.ended_at_host(action));
        self.drag_tells(ended.unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn l_fr5_text_is_there_at_once_and_its_looks_when_they_are_pasted() {
        use HostFormat::{Html, Picture, Rtf, Text};
        let offered = names(&["image/png", "text/html", "text/plain", "text/rtf", "x/own"]);
        let looks = vec![Html, Rtf, Picture];
        assert_eq!(split(&offered, false), (Some(Text), looks));
        assert_eq!(split(&offered[..1], false), (Some(Picture), Vec::new()));
        assert_eq!(split(&offered[1..2], false), (None, vec![Html]));
        assert_eq!(split(&offered[4..], false), (None, Vec::new()));
        // Of files their paths are there at once.
        let files = names(&["text/uri-list", "text/plain"]);
        assert_eq!(split(&files, true), (None, vec![Text]));
    }

    #[test]
    fn l_fr5_what_the_user_copied_has_every_name_an_app_looks_for() {
        let mut holds = Holds {
            formats: vec![HostFormat::Files, HostFormat::Text, HostFormat::Picture],
            files: Vec::new(),
        };
        let without_files = names(&[
            "text/plain;charset=utf-8",
            "UTF8_STRING",
            "text/plain",
            "image/png",
        ]);
        assert_eq!(holds.names(), without_files);
        holds.files = vec![PathBuf::from(r"C:\Users\me\a.txt")];
        assert_eq!(holds.names()[0], "text/uri-list");
    }

    #[test]
    fn l_fr5_a_long_text_crosses() {
        let long = vec![b'a'; 3 * 1024 * 1024];
        assert_eq!(whole(&long[..]), Ok(long));
    }
}
