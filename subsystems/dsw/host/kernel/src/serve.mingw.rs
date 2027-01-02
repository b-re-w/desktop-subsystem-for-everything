//! What the kernel's process does for the other programs of DSW while the guest runs: it has programs opened in the guest,
//! and has the windows there shown.
//!
//! The guest's service and this process have one connection ([`dsw_nt::link`]), which all of it goes through. Programs that
//! want something opened come and go ([`dsw_link::programs`]). The window manager is started with the guest's first window
//! and let go of with the last, so that nothing of it is there while nothing is shown.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dsw_link::programs::{self, HELLO};
use dsw_link::windows::{accept_manager, hear, FromManager, ToManager};
use dsw_nt::input::Input;
use dsw_nt::link::Link;
use dsx_base::background_process::{spawn, Background};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{MemoryFrameTaken, OpenProgram, ProgramOpened, StopSystem};
use dsx_guest_windows::{checked, decode, encode, host_accept, local_hello, send_on};
use dsx_memory::{Lent, Pool, PAGE};
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_protocol::queue::{channel, Sender};
use dsx_transport::accept_wait::serve_each;
use dsx_transport::{Closer, Connection, Listener, Stop};
use dsx_window::input::InputEvent;

use crate::glass::Glass;
use crate::input;
use crate::news::{told, Guest};
use crate::panes::{Panes, SCREEN};
use crate::seat::Seat;
use crate::turns::{of_text, Step, Turns};

/// How long the window manager has to begin.
const BEGINS: Duration = Duration::from_secs(30);
/// How large the guest's screen is where the host has none that is known.
const SIZE: (u32, u32) = (1280, 800);
/// How long a guest has to end by itself. Windows gives its own programs and services less than this.
const ENDS: Duration = Duration::from_secs(60);
/// How long until a guest is ended that is just between two starts.
const AGAIN: Duration = Duration::from_secs(1);
/// How many programs may wait for the guest or for what they had opened.
const MOST: usize = 256;

fn own_hello() -> dsx_guest_windows::types::Hello {
    local_hello(concat!("dsw-kernel ", env!("CARGO_PKG_VERSION")), "")
}

/// A program of the host's that waits for what becomes of one that it had opened.
struct Waits {
    /// Its own number for that, and the number of its connection.
    request_id: u32,
    client: u32,
    says: Sender<Body>,
    /// What the guest was asked, until it did it. A guest that starts anew meanwhile is asked again.
    asks: Option<Body>,
}

#[derive(Default)]
struct State {
    /// The guest's service, once it is there.
    guest: Option<(Arc<Link>, u64)>,
    /// By the numbers that the guest has for what was opened.
    waits: HashMap<u32, Waits>,
    last: u32,
    /// Which service of the guest's heard all that was asked.
    service: String,
}

/// The programs of the host's that come. It is there over all starts of the guest.
pub struct Serving {
    state: Mutex<State>,
    /// The guest's screen, as long as somebody has a program open there.
    pub glass: Arc<Glass>,
    /// The guest has a window.
    has_windows: AtomicBool,
    stop: Stop,
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Serving {
    /// Waits for programs from now on. An error when another guest of this user's runs already, or no place can be had.
    pub fn begin() -> Result<Arc<Serving>, String> {
        let place = programs::place()?;
        let mut listener = LinkListener::bind(&place, Carries::Frames, None)
            .map_err(|why| format!("waiting for programs at {place}: {why}"))?;
        let stop = Stop::new();
        let serving = Arc::new(Serving {
            state: Mutex::default(),
            glass: Arc::new(Glass::new(screen().unwrap_or(SIZE))),
            has_windows: AtomicBool::new(false),
            stop: stop.clone(),
        });
        let serves = Arc::downgrade(&serving);
        let thread = std::thread::Builder::new().name("dsw-programs".to_owned());
        let waits = thread.spawn(move || {
            let ended = serve_each(
                &mut listener,
                |listener| listener.accept(None),
                &stop,
                "dsw-program",
                |why| println!("a program of the host's is not heard: {why}"),
                move |_hold, connection| {
                    if let Some(serving) = serves.upgrade() {
                        serving.attend(connection);
                    }
                },
            );
            if let Err(why) = ended {
                println!("no more programs of the host's are heard: {why}");
            }
        });
        waits.map_err(|why| why.to_string())?;
        Ok(serving)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hears one program of the host's to its end.
    fn attend(&self, mut client: Box<dyn Connection>) {
        if let Err(why) = host_accept(&mut *client, &own_hello(), HELLO) {
            println!("a program of the host's is another build's: {why}");
            return;
        }
        let Some(mut sender) = client.try_clone_sender() else {
            return;
        };
        let (says, said) = channel::<Body>();
        let writes = std::thread::Builder::new().name("dsw-program-tell".to_owned());
        let writes = writes.spawn(move || {
            while let Ok(body) = said.recv() {
                if send_on(&mut *sender, body).is_err() {
                    break;
                }
            }
        });
        if writes.is_err() {
            return;
        }
        let number = self.numbered();
        while let Ok(frame) = client.recv(None) {
            match decode(&frame) {
                Ok(Body::OpenProgram(asks)) => {
                    let own = asks.request_id;
                    self.asks(number, own, &says, |request_id| {
                        Body::OpenProgram(OpenProgram { request_id, ..asks })
                    });
                }
                Ok(Body::StopSystem(stop)) => {
                    let own = stop.request_id;
                    end_late(own, says.clone());
                    self.asks(number, own, &says, |request_id| {
                        Body::StopSystem(StopSystem { request_id })
                    });
                }
                _ => break,
            }
        }
        // What it had opened goes on without it.
        self.state().waits.retain(|_, one| one.client != number);
        self.looks();
    }

    fn numbered(&self) -> u32 {
        let mut state = self.state();
        state.last = state.last.wrapping_add(1).max(1);
        state.last
    }

    /// Asks the guest for what `of` makes of a number, for the program `client` that calls it `own`.
    fn asks(&self, client: u32, own: u32, says: &Sender<Body>, of: impl FnOnce(u32) -> Body) {
        let number = self.numbered();
        let asks = of(number);
        let waits = Waits {
            request_id: own,
            client,
            says: says.clone(),
            asks: Some(asks.clone()),
        };
        let mut state = self.state();
        if state.waits.len() >= MOST {
            let error = "too much waits for the guest already".to_owned();
            let _ = says.send(Body::ProgramOpened(ProgramOpened {
                request_id: own,
                error,
                ..ProgramOpened::default()
            }));
            return;
        }
        state.waits.insert(number, waits);
        let guest = state.guest.clone();
        drop(state);
        self.looks();
        // One that is not there yet, or is gone just now, hears of it when it comes.
        if let Some((link, with)) = guest {
            let _ = link.send(with, encode(asks));
        }
    }

    /// Keeps the screen's picture while somebody has a program opened, from before its first window is painted, or while a
    /// window is there.
    fn looks(&self) {
        let is_wanted = self.has_windows.load(Ordering::SeqCst) || !self.state().waits.is_empty();
        if let Err(why) = self.glass.is_wanted(is_wanted) {
            println!("menus are not shown: {why}");
        }
    }

    /// The guest's service `build` is there, by `link`. One that is new is asked for all that was not done yet.
    fn guest_came(&self, build: &str, link: &Arc<Link>, with: u64) {
        let mut state = self.state();
        state.guest = Some((Arc::clone(link), with));
        let is_new = state.service != build;
        state.service = build.to_owned();
        let asks = state.waits.values().filter_map(|one| one.asks.clone());
        let asks: Vec<Body> = asks.filter(|_| is_new).collect();
        drop(state);
        for body in asks {
            let _ = link.send(with, encode(body));
        }
    }

    /// The guest is over, and with it every program that was opened there.
    fn guest_ended(&self) {
        let mut state = self.state();
        (state.guest, state.service) = (None, String::new());
        state.waits.retain(|_, one| {
            let goes_on = one.asks.is_some();
            if !goes_on {
                let _ = one.says.send(Body::ProgramOpened(ProgramOpened {
                    request_id: one.request_id,
                    error: "the guest started again, and the program is gone".to_owned(),
                    ..ProgramOpened::default()
                }));
            }
            goes_on
        });
    }

    /// Tells whoever had the program opened what became of it.
    fn answer(&self, mut body: Body) {
        let (number, is_last) = match &body {
            Body::ProgramOpened(told) => (told.request_id, !told.error.is_empty()),
            Body::ProgramEnded(told) => (told.request_id, true),
            _ => return,
        };
        let mut state = self.state();
        let Some(one) = state.waits.get_mut(&number) else {
            return;
        };
        match &mut body {
            Body::ProgramOpened(told) => told.request_id = one.request_id,
            Body::ProgramEnded(told) => told.request_id = one.request_id,
            _ => {}
        }
        one.asks = None;
        let _ = one.says.send(body);
        if is_last {
            state.waits.remove(&number);
        }
    }

    /// Hears the guest of `link`, whose memory is `memory`, and has its windows shown, until it is over. What the user does in
    /// them goes to `input`.
    pub fn serve(&self, link: &Arc<Link>, memory: &Pool, input: &Arc<Input>) {
        let mut last = 0;
        while let Ok(with) = link.accept(last, None) {
            last = with;
            let mut guest = Guest::new(link, with);
            match host_accept(&mut guest, &own_hello(), HELLO) {
                Ok(peer) => {
                    crate::steps::came(&format!("the guest: {} is there", peer.build));
                    self.guest_came(&peer.build, link, with);
                }
                Err(why) => {
                    println!("the guest: nobody tells of its windows: {why}");
                    guest.close();
                    continue;
                }
            }
            let mut shown = Shown::new(self, (link, with), memory, input);
            while let Ok(frame) = guest.recv(None) {
                let heard = decode(&frame).map_err(|why| why.to_string());
                let done = heard.and_then(|body| match body {
                    Body::ProgramOpened(_) | Body::ProgramEnded(_) => {
                        checked::program(&body)?;
                        crate::steps::came(&format!("the guest: {}", told(&body)));
                        self.answer(body);
                        Ok(())
                    }
                    body => shown.hear(body),
                });
                if let Err(why) = done {
                    println!("the guest says what cannot be: {why}");
                    break;
                }
                let has_windows = !locked(&shown.out).panes.is_empty();
                self.has_windows.store(has_windows, Ordering::SeqCst);
                self.looks();
            }
            self.state().guest = None;
            drop(shown);
            guest.close();
            self.has_windows.store(false, Ordering::SeqCst);
            self.looks();
        }
        self.guest_ended();
    }
}

/// Ends the guest when it is still there after [`ENDS`], and tells whoever asked for its end, by the number `request_id`.
/// This process ends with the guest, so there is nothing to call off.
fn end_late(request_id: u32, says: Sender<Body>) {
    let thread = std::thread::Builder::new().name("dsw-end".to_owned());
    let waits = thread.spawn(move || {
        std::thread::sleep(ENDS);
        let error = format!(
            "the guest did not end in {} seconds, and is ended as it is",
            ENDS.as_secs()
        );
        println!("{error}");
        let _ = says.send(Body::ProgramOpened(ProgramOpened {
            request_id,
            error,
            ..ProgramOpened::default()
        }));
        while !crate::end_guest() {
            std::thread::sleep(AGAIN);
        }
    });
    if let Err(why) = waits {
        println!("a guest that does not end by itself goes on: {why}");
    }
}

/// The window manager, as long as it is wanted.
struct Manager {
    says: ToManager,
    closer: Closer,
    /// It is let go of, and its end is no news.
    is_over: Arc<AtomicBool>,
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::SeqCst);
        self.closer.close();
    }
}

/// What goes to the window manager, which several threads have something for.
struct Out {
    panes: Panes,
    manager: Option<Manager>,
    /// The window manager has the screen's picture.
    has_screen: bool,
    glass: Arc<Glass>,
    /// The connection with the guest.
    link: Arc<Link>,
    with: u64,
}

impl Out {
    /// Says `all` to the window manager, and to the guest what it is to hear now. The manager's end is heard of by the
    /// thread that waits for what it says.
    fn say(&mut self, all: impl IntoIterator<Item = Body>) {
        for body in self.panes.tells() {
            let _ = self.link.send(self.with, encode(body));
        }
        let Some(manager) = &mut self.manager else {
            return;
        };
        for body in all {
            let is_screens = match &body {
                Body::MemoryFrame(frame) => frame.layers.iter().any(|one| one.image == SCREEN),
                _ => false,
            };
            if is_screens && !self.has_screen {
                match self.glass.lent() {
                    Some(Ok((memory, told))) => {
                        manager.says.lend(&memory);
                        manager.says.say(Body::LentBuffer(told));
                    }
                    Some(Err(why)) => println!("menus are not shown: {why}"),
                    None => {}
                }
                // Once, whatever came of it: a frame of a buffer that is not there is left out.
                self.has_screen = true;
            }
            manager.says.say(body);
        }
    }

    /// The guest, by `link`, hears that the window manager read this frame, where it is one of its own.
    fn taken(&mut self, taken: &MemoryFrameTaken) {
        let (own, next) = self.panes.taken(taken);
        if let Some(own) = own {
            let _ = self.link.send(self.with, encode(own));
        }
        self.say(next);
    }
}

/// The windows of the guest while one connection with it lasts.
struct Shown<'a> {
    link: &'a Arc<Link>,
    with: u64,
    memory: &'a Pool,
    input: &'a Arc<Input>,
    glass: Arc<Glass>,
    seat: Arc<Mutex<Seat>>,
    hands: Arc<Hands>,
    out: Arc<Mutex<Out>>,
    /// The window manager did not begin, and is not tried again with this connection.
    has_failed: bool,
    /// An app told of where it types.
    has_typed: bool,
    /// The size and the scale that each window was told with last.
    sizes: HashMap<i32, (i32, i32, u32)>,
}

impl Drop for Shown<'_> {
    fn drop(&mut self) {
        // Whoever waits for the screen goes.
        self.glass.waits();
        locked(&self.out).manager = None;
    }
}

fn locked<T>(one: &Mutex<T>) -> MutexGuard<'_, T> {
    one.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<'a> Shown<'a> {
    fn new(
        serving: &Serving,
        (link, with): (&'a Arc<Link>, u64),
        memory: &'a Pool,
        input: &'a Arc<Input>,
    ) -> Shown<'a> {
        let glass = Arc::clone(&serving.glass);
        let seat = Arc::<Mutex<Seat>>::default();
        let out = Arc::new(Mutex::new(Out {
            panes: Panes::new(glass.size()),
            manager: None,
            has_screen: false,
            glass: Arc::clone(&glass),
            link: Arc::clone(link),
            with,
        }));
        let (looks, shows, number) = (Arc::clone(&glass), Arc::clone(&out), glass.waits());
        let thread = std::thread::Builder::new().name("dsw-screen".to_owned());
        let waits = thread.spawn(move || {
            while let Some(new) = looks.next(number) {
                let mut out = locked(&shows);
                let frames = out.panes.painted(new);
                out.say(frames);
            }
        });
        if let Err(why) = waits {
            println!("menus are not shown: {why}");
        }
        Shown {
            link,
            with,
            memory,
            input,
            glass,
            hands: Arc::new(Hands {
                turns: Mutex::default(),
                link: Arc::clone(link),
                with,
                seat: Arc::clone(&seat),
                input: Arc::clone(input),
                screen: serving.glass.size(),
            }),
            seat,
            out,
            has_failed: false,
            has_typed: false,
            sizes: HashMap::new(),
        }
    }

    fn hear(&mut self, body: Body) -> Result<(), String> {
        match body {
            Body::LentBuffer(lent) => {
                checked::picture(&body)?;
                // One that the guest took back meanwhile, as of a window that closed, is none any more.
                let Some(pages) = self.link.lent_pages(lent.image) else {
                    return Ok(());
                };
                if pages.len() as u64 * PAGE != lent.length || lent.image == SCREEN {
                    return Err(format!("the buffer {} is not lent so", lent.image));
                }
                let failed = |why: std::io::Error| format!("lending a picture on: {why}");
                for page in &pages {
                    self.memory.commit(*page, PAGE).map_err(failed)?;
                }
                let pages = Lent::new(self.memory, 0, &pages).map_err(failed)?;
                let mut out = locked(&self.out);
                if let Some(manager) = &mut out.manager {
                    manager.says.lend(&pages.to_bytes());
                }
                out.say([body]);
            }
            Body::LentBufferGone(gone) => {
                checked::picture(&body)?;
                let mut out = locked(&self.out);
                out.panes.gone(gone.image);
                out.say([body]);
            }
            Body::MemoryFrame(frame) => {
                checked::picture(&Body::MemoryFrame(frame.clone()))?;
                if frame.layers.iter().any(|layer| layer.image == SCREEN) {
                    return Err("a picture of a buffer that is not lent".to_owned());
                }
                let (display_id, number) = (frame.display_id, frame.frame);
                let is_picture = !frame.layers.is_empty();
                let mut out = locked(&self.out);
                let has_manager = out.manager.is_some();
                let shown = out.panes.captured(frame).filter(|_| has_manager);
                if shown.is_none() && is_picture {
                    // Nobody reads it, and the guest is not to wait for that.
                    let frame = number;
                    let taken = encode(Body::MemoryFrameTaken(MemoryFrameTaken {
                        display_id,
                        frame,
                    }));
                    let _ = self.link.send(self.with, taken);
                }
                out.say(shown);
            }
            Body::ImeEditor(_) | Body::ImeCursor(_) => {
                checked::typed(&body)?;
                if !std::mem::replace(&mut self.has_typed, true) {
                    println!(
                        "the guest: an app has the host's input method, and says where it types"
                    );
                }
                locked(&self.out).say([body]);
            }
            Body::TextDone(told) => {
                checked::typed(&body)?;
                self.hands.done(told.window_id, told.count);
            }
            Body::GuestSays(_) => {
                checked::news(&body)?;
                println!("the guest: {}", told(&body));
            }
            body => {
                checked::news(&body)?;
                self.tell_size(&body);
                {
                    let mut seat = locked(&self.seat);
                    for event in seat.hear(&body) {
                        input::pointer(self.input, &event, self.glass.size());
                    }
                }
                if let Body::WindowRemoved(gone) = &body {
                    self.hands.gone(gone.task_id);
                }
                let is_first = matches!(body, Body::WindowUpdated(_))
                    && locked(&self.out).manager.is_none()
                    && !self.has_failed;
                if is_first {
                    match self.begin_manager() {
                        Ok(manager) => {
                            let mut out = locked(&self.out);
                            (out.manager, out.has_screen) = (Some(manager), false);
                        }
                        Err(why) => {
                            println!("the guest's windows are not shown: {why}");
                            self.has_failed = true;
                        }
                    }
                }
                let mut out = locked(&self.out);
                let frames = out.panes.hear(&body);
                out.say([body]);
                out.say(frames);
                if out.panes.is_empty() {
                    out.manager = None;
                }
            }
        }
        Ok(())
    }

    /// Writes down what a window's size and scale are where they are new. The user sees each of these, and only the two sides
    /// together say who began it.
    fn tell_size(&mut self, body: &Body) {
        match body {
            Body::WindowUpdated(said) => {
                let Some(window) = &said.window else { return };
                let at = window.bounds.unwrap_or_default();
                let now = (at.right - at.left, at.bottom - at.top, window.density_dpi);
                if self.sizes.insert(window.task_id, now) != Some(now) {
                    let (width, height, dpi) = now;
                    crate::steps::came(&format!(
                        "the guest: the window {} is {width} by {height}, drawn for {dpi} dots an inch{}",
                        window.task_id,
                        match said.maximize_button {
                            Some(_) => "",
                            None => ", without buttons that Windows knows of",
                        }
                    ));
                }
            }
            Body::WindowRemoved(gone) => {
                self.sizes.remove(&gone.task_id);
            }
            _ => {}
        }
    }

    fn begin_manager(&self) -> Result<Manager, String> {
        let process = std::process::id();
        let place = format!("{}-windows-{process}", programs::place()?);
        let mut listener = LinkListener::bind(&place, Carries::Frames, None)
            .map_err(|why| format!("{place}: {why}"))?;
        let own = std::env::current_exe().map_err(|why| why.to_string())?;
        let program: PathBuf = own.with_file_name("dsw-wm.exe");
        let mut begins = Background::new(&program);
        let words = ["--place", &place, "--kernel", &process.to_string()];
        begins.args = words.map(str::to_owned).to_vec();
        spawn(&begins).map_err(|why| format!("{}: {why}", program.display()))?;
        let came = listener.accept(Some(BEGINS));
        let mut manager = came.map_err(|why| format!("the window manager did not come: {why}"))?;
        let says = accept_manager(&mut *manager)?;
        let closer = manager.closer().map_err(|why| why.to_string())?;
        let is_over = Arc::new(AtomicBool::new(false));
        let (link, with, ends) = (Arc::clone(self.link), self.with, Arc::clone(&is_over));
        let hands = Arc::clone(&self.hands);
        let out = Arc::clone(&self.out);
        let thread = std::thread::Builder::new().name("dsw-window-manager".to_owned());
        let waits = thread.spawn(move || {
            let mut wanted = HashMap::new();
            while let Ok(heard) = hear(&mut *manager) {
                if let FromManager::Said(Body::WindowConfigure(now)) = &heard {
                    let size = (now.width, now.height);
                    let has_size = !now.keeps_size && size != (0, 0);
                    if has_size && wanted.insert(now.window_id, size) != Some(size) {
                        let id = now.window_id;
                        println!("the window {id} is to be {} by {}", size.0, size.1);
                    }
                }
                match heard {
                    FromManager::Said(Body::MemoryFrameTaken(taken)) => {
                        locked(&out).taken(&taken);
                    }
                    FromManager::Said(body) if of_text(&body).is_some() => {
                        hands.comes(of_text(&body).unwrap_or(0), Step::Text(body));
                    }
                    FromManager::Said(body) => {
                        if let Body::RequestFrame(asked) = &body {
                            let mut out = locked(&out);
                            let frames = out.panes.wanted(asked.task_id);
                            out.say(frames);
                        }
                        if link.send(with, encode(body)).is_err() {
                            break;
                        }
                    }
                    FromManager::Did(event) => hands.comes(event.task_id(), Step::Did(event)),
                }
            }
            if !ends.load(Ordering::SeqCst) {
                println!("the window manager ended, and another one begins");
                // The guest begins anew with it, and says all of its windows again.
                link.close(with);
            }
        });
        waits.map_err(|why| why.to_string())?;
        Ok(Manager {
            says,
            closer,
            is_over,
        })
    }
}

/// Gives the guest what the user typed and did, in the order in which that was done.
struct Hands {
    turns: Mutex<Turns>,
    link: Arc<Link>,
    with: u64,
    seat: Arc<Mutex<Seat>>,
    input: Arc<Input>,
    screen: (u32, u32),
}

impl Hands {
    fn comes(&self, window: i32, step: Step) {
        // Held until the guest has it all, so that two threads do not turn the order around.
        let mut turns = locked(&self.turns);
        let go = turns.comes(window, step);
        self.go(go);
    }

    fn done(&self, window: i32, count: u32) {
        let mut turns = locked(&self.turns);
        let go = turns.done(window, count);
        self.go(go);
    }

    fn gone(&self, window: i32) {
        let mut turns = locked(&self.turns);
        let go = turns.gone(window);
        self.go(go);
    }

    fn go(&self, all: Vec<Step>) {
        for step in all {
            match step {
                // A guest that is gone is heard of where it is listened to.
                Step::Text(body) => {
                    let _ = self.link.send(self.with, encode(body));
                }
                Step::Did(event) => does(&event, &self.seat, &self.input, self.screen),
            }
        }
    }
}

/// Gives the guest what the user did in one of its windows.
fn does(event: &InputEvent, seat: &Mutex<Seat>, input: &Input, screen: (u32, u32)) {
    match event {
        InputEvent::Pointer(pointer) => {
            // Held until the guest has it all, so that two threads do not turn the order around.
            let mut seat = locked(seat);
            for event in seat.pointer(*pointer) {
                input::pointer(input, &event, screen);
            }
        }
        InputEvent::Capture(capture) => input::captured(input, capture),
        InputEvent::Seat(key) => input::keyboard(input, key),
        InputEvent::Key(_) | InputEvent::Ime(_) => {}
    }
}

/// Tells `dsw` that it is waited for, or why not. That one started this program with a pipe for it in the place of what a
/// program reads. Whoever starts it by hand has none there and reads the same in what it prints.
pub fn tell_starter(how: &Result<(), String>) {
    use std::io::Write;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    static TOLD: AtomicBool = AtomicBool::new(false);
    let input = std::io::stdin().as_raw_handle();
    // SAFETY: only a question.
    let kind = unsafe { windows_sys::Win32::Storage::FileSystem::GetFileType(input) };
    let is_pipe = kind == windows_sys::Win32::Storage::FileSystem::FILE_TYPE_PIPE;
    if input.is_null() || !is_pipe || TOLD.swap(true, Ordering::SeqCst) {
        return;
    }
    // SAFETY: nobody reads a pipe's writing end, so nobody else uses it, and it is closed here once.
    let mut starter = unsafe { std::fs::File::from_raw_handle(input) };
    let word = match how {
        Ok(()) => String::new(),
        Err(why) => why.clone(),
    };
    let _ = starter.write_all(format!("{word}\n").as_bytes());
    // Nothing is read from here on: the number may be that of something else soon.
    // SAFETY: a number of this process's own.
    unsafe {
        use windows_sys::Win32::System::Console::{SetStdHandle, STD_INPUT_HANDLE};
        SetStdHandle(STD_INPUT_HANDLE, std::ptr::null_mut());
    }
}

/// The scale that the guest draws at, in points for an inch: that of the host's main monitor as the guest starts. Its windows
/// are as sharp there as any other, and are shown larger or smaller on a monitor of another scale.
pub fn scale() -> u32 {
    let screens = dsx_window::window_monitors::desktop_screens();
    let main = screens.iter().find(|screen| screen.monitor.main);
    main.or(screens.first())
        .map_or(96, |screen| screen.monitor.dpi)
}

/// The part of the host's main monitor that is for windows, from that monitor's corner.
pub fn work() -> Option<[i32; 4]> {
    let screens = dsx_window::window_monitors::desktop_screens();
    let main = screens.iter().find(|screen| screen.monitor.main)?;
    let ((left, top, ..), work) = (main.area, main.monitor.work);
    Some([work.0 - left, work.1 - top, work.2 - left, work.3 - top])
}

/// How large the guest's one screen is. It stands for each of the host's monitors, whichever a window is on, so a window that
/// fills any of them fits on it.
fn screen() -> Option<(u32, u32)> {
    let screens = dsx_window::window_monitors::desktop_screens().into_iter();
    let all: Vec<_> = screens
        .map(|screen| {
            let (left, top, right, bottom) = screen.area;
            let size = ((right - left).max(0) as u32, (bottom - top).max(0) as u32);
            (size, screen.monitor.dpi)
        })
        .collect();
    dsw_guest_windows::scale::screen(&all, scale())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_guest_windows::types::ProgramEnded;

    #[test]
    fn w_fr5_who_had_a_program_opened_hears_of_it_by_their_own_number_and_a_guest_that_starts_anew_is_asked_again(
    ) {
        let serving = Serving {
            state: Mutex::default(),
            glass: Arc::new(Glass::new((64, 64))),
            has_windows: AtomicBool::new(false),
            stop: Stop::new(),
        };
        let (says, heard) = channel();
        let asks = |own| {
            let mut number = 0;
            serving.asks(1, own, &says, |request_id| {
                number = request_id;
                Body::OpenProgram(OpenProgram {
                    request_id,
                    path: "notepad".to_owned(),
                    ..OpenProgram::default()
                })
            });
            number
        };
        let (first, other) = (asks(7), asks(8));
        assert!(first != 0 && first != other);
        // The screen is looked at from before the first window on.
        assert!(serving.glass.lent().is_some());
        let opened = |request_id, error: &str| {
            Body::ProgramOpened(ProgramOpened {
                request_id,
                error: error.to_owned(),
                ..ProgramOpened::default()
            })
        };
        // What is not open yet waits for the next start, and nobody hears of this one's end.
        serving.guest_ended();
        assert!(heard.try_recv().is_err());
        serving.answer(opened(first, ""));
        assert_eq!(heard.try_recv().unwrap(), opened(7, ""));
        serving.answer(opened(other, "it is not there"));
        assert_eq!(heard.try_recv().unwrap(), opened(8, "it is not there"));
        assert_eq!(serving.state().waits.len(), 1);
        let ended = |request_id| {
            Body::ProgramEnded(ProgramEnded {
                request_id,
                code: 5,
            })
        };
        let third = asks(9);
        serving.answer(opened(third, ""));
        serving.answer(ended(third));
        assert_eq!(heard.try_iter().last(), Some(ended(9)));
        // One that was open is gone with the guest.
        serving.guest_ended();
        let Ok(Body::ProgramOpened(told)) = heard.try_recv() else {
            panic!("nobody is told that the program is gone");
        };
        assert!(told.request_id == 7 && !told.error.is_empty());
        assert!(serving.state().waits.is_empty());
        // Nothing comes of an answer that nobody waits for.
        serving.answer(ended(third));
        assert!(heard.try_recv().is_err());
        serving.looks();
        assert!(serving.glass.lent().is_none());
    }
}
