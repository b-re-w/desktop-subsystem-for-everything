//! The windows of the distributions' apps on a Linux host: each is a window of the host's own
//! Wayland desktop, and its app's buffers go there as they are.
//!
//! What the desktop says of a window goes to the app as it is (its size, its states, its scale),
//! and what the app asks of its window goes to the desktop, so the app is moved, sized, snapped
//! and closed as every other app of the desktop is.

#[path = "desktop/clips.linux.rs"]
mod clips;
#[path = "desktop/pen.linux.rs"]
mod pen;
#[path = "desktop/seat.linux.rs"]
mod seat;
#[path = "desktop/shm.linux.rs"]
mod shm;
#[path = "desktop/title_bar.linux.rs"]
mod title_bar;
#[path = "desktop/window.linux.rs"]
mod window;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use dsl_windows_protocol::types::envelope::Body;
use dsl_windows_protocol::types::{BufferFormat, BufferFormats, Monitor, Monitors};
use dsx_protocol::control;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_compositor::WlCompositor,
    wl_output::{self, WlOutput},
    wl_registry::{self, WlRegistry},
    wl_shm::WlShm,
    wl_subcompositor::WlSubcompositor,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
    presentation_time::client::wp_presentation::{self, WpPresentation},
    viewporter::client::wp_viewporter::WpViewporter,
};
use wayland_protocols::xdg::{
    activation::v1::client::xdg_activation_v1::XdgActivationV1,
    decoration::zv1::client::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
    shell::client::xdg_wm_base::{self, XdgWmBase},
    toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::{self, XdgToplevelIconManagerV1},
    xdg_output::zv1::client::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1,
        zxdg_output_v1::{self, ZxdgOutputV1},
    },
};

use super::buffers::BufferEvent;
use super::guests::{Guest, GuestEvent};

/// What the desktop's loop is woken with.
pub enum Event {
    Guest(GuestEvent),
    Buffer(BufferEvent),
    /// The files another program of the host holds were read from its list.
    Files(clips::Listed),
    /// The user made the desktop dark, or light.
    Dark(bool),
    /// The guests are gone.
    End,
}

/// The way into the desktop's loop, from any thread.
#[derive(Clone)]
pub struct Door {
    sender: Sender<Event>,
    bell: Arc<File>,
}

impl Door {
    pub fn send(&self, event: Event) {
        if self.sender.send(event).is_ok() {
            let _ = (&*self.bell).write_all(&1u64.to_ne_bytes());
        }
    }
}

impl super::guests::Hears for Door {
    fn hear(&self, event: GuestEvent) {
        self.send(Event::Guest(event));
    }
}

impl super::buffers::Shows for Door {
    fn show(&self, event: BufferEvent) {
        self.send(Event::Buffer(event));
    }
}

/// The way in, and what comes through it.
pub fn door() -> io::Result<(Door, Inside)> {
    // SAFETY: makes a descriptor, which is nobody else's.
    let raw = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: made just now.
    let bell = Arc::new(File::from(unsafe { OwnedFd::from_raw_fd(raw) }));
    let (sender, events) = std::sync::mpsc::channel();
    Ok((
        Door {
            sender,
            bell: Arc::clone(&bell),
        },
        Inside { events, bell },
    ))
}

pub struct Inside {
    events: Receiver<Event>,
    bell: Arc<File>,
}

/// One monitor, as the desktop says it.
#[derive(Default)]
struct Output {
    output: Option<WlOutput>,
    about: Option<ZxdgOutputV1>,
    name: String,
    /// The mode's size, as it is seen (turned with the monitor).
    pixels: (i32, i32),
    turned: bool,
    refresh: i32,
    scale: i32,
    /// Where it is and how large, in the desktop's units.
    place: (i32, i32),
    size: (i32, i32),
}

impl Output {
    fn monitor(&self, main: bool) -> Monitor {
        let (mut width, mut height) = self.pixels;
        if self.turned {
            std::mem::swap(&mut width, &mut height);
        }
        let scale = if self.size.0 > 0 {
            f64::from(width) / f64::from(self.size.0)
        } else {
            f64::from(self.scale.max(1))
        };
        let left = (f64::from(self.place.0) * scale).round() as i32;
        let top = (f64::from(self.place.1) * scale).round() as i32;
        let area = control::Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        Monitor {
            name: self.name.clone(),
            area: Some(area),
            // The desktop tells no app where its own panels are.
            work_area: Some(area),
            scale_120: (scale * 120.0).round() as u32,
            refresh_mhz: self.refresh.max(0) as u32,
            main,
        }
    }
}

struct Globals {
    compositor: WlCompositor,
    subcompositor: WlSubcompositor,
    shm: WlShm,
    shell: XdgWmBase,
    dmabuf: ZwpLinuxDmabufV1,
    viewporter: WpViewporter,
    fractional: Option<WpFractionalScaleManagerV1>,
    decorations: Option<ZxdgDecorationManagerV1>,
    presentation: Option<WpPresentation>,
    activation: Option<XdgActivationV1>,
    icons: Option<XdgToplevelIconManagerV1>,
    outputs: Option<ZxdgOutputManagerV1>,
}

/// What an app is called and looks like, by its app ID.
#[derive(Default)]
struct App {
    name: String,
    icon: Vec<u8>,
}

/// A guest and what is known of its apps.
struct Peer {
    guest: Guest,
    apps: HashMap<String, App>,
}

pub struct State {
    connection: Connection,
    qh: QueueHandle<State>,
    globals: Globals,
    /// The buffers the desktop shows: their DRM format and modifier.
    formats: BTreeSet<(u32, u64)>,
    peers: HashMap<u32, Peer>,
    /// The windows by the number the frames name them by, which is of no other window ever.
    windows: BTreeMap<u32, window::Window>,
    /// The number of a guest's window.
    numbers: HashMap<(u32, i32), u32>,
    last_window: u32,
    images: HashMap<(u32, u32), window::Image>,
    outputs: BTreeMap<u32, Output>,
    /// The clock the desktop gives its times on.
    clock: Option<u32>,
    icon_side: u32,
    text: Option<dsx_window::compositor::text::Text>,
    /// Whether the desktop is dark, once a title bar had to know.
    dark: Option<bool>,
    seat: seat::Seat,
    clips: clips::Desk,
    door: Door,
    /// The guests are gone.
    ended: bool,
}

pub struct Desktop {
    queue: EventQueue<State>,
    state: State,
}

impl Desktop {
    /// Connects to the desktop the session names (`WAYLAND_DISPLAY`).
    pub fn connect(door: Door) -> Result<Desktop, String> {
        let connection = Connection::connect_to_env()
            .map_err(|error| format!("cannot reach the Wayland desktop: {error}"))?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)
            .map_err(|error| format!("the Wayland desktop does not say what it has: {error}"))?;
        let qh = queue.handle();
        let missing = |what: &str| format!("the Wayland desktop has no {what}");
        let bound = Globals {
            compositor: globals
                .bind(&qh, 4..=6, ())
                .map_err(|_| missing("wl_compositor"))?,
            subcompositor: globals
                .bind(&qh, 1..=1, ())
                .map_err(|_| missing("wl_subcompositor"))?,
            shm: globals
                .bind(&qh, 1..=1, ())
                .map_err(|_| missing("wl_shm"))?,
            shell: globals
                .bind(&qh, 1..=6, ())
                .map_err(|_| missing("xdg_wm_base"))?,
            dmabuf: globals
                // Version 3 says its formats one by one, and later ones in a table.
                .bind(&qh, 3..=3, ())
                .map_err(|_| missing("zwp_linux_dmabuf_v1, which shows what the GPU drew"))?,
            viewporter: globals
                .bind(&qh, 1..=1, ())
                .map_err(|_| missing("wp_viewporter"))?,
            fractional: globals.bind(&qh, 1..=1, ()).ok(),
            decorations: globals.bind(&qh, 1..=1, ()).ok(),
            presentation: globals.bind(&qh, 1..=1, ()).ok(),
            activation: globals.bind(&qh, 1..=1, ()).ok(),
            icons: globals.bind(&qh, 1..=1, ()).ok(),
            outputs: globals.bind(&qh, 2..=3, ()).ok(),
        };
        let seat = seat::Seat::bind(&globals, &qh);
        let clips = clips::Desk::bind(&globals, &qh, seat.seat.as_ref());
        let text = dsx_window::compositor::text::Text::load()
            .map_err(|why| eprintln!("dsl-hostd: title bars show no names: {why}"))
            .ok();
        let mut state = State {
            connection: connection.clone(),
            qh: qh.clone(),
            globals: bound,
            formats: BTreeSet::new(),
            peers: HashMap::new(),
            windows: BTreeMap::new(),
            numbers: HashMap::new(),
            last_window: 0,
            images: HashMap::new(),
            outputs: BTreeMap::new(),
            clock: None,
            icon_side: 64,
            text,
            dark: None,
            seat,
            clips,
            door,
            ended: false,
        };
        globals.contents().with_list(|all| {
            for global in all {
                if global.interface == WlOutput::interface().name {
                    state.add_output(globals.registry(), global.name, global.version);
                }
            }
        });
        // What the desktop has to say of what was bound, before the first guest is told.
        queue
            .roundtrip(&mut state)
            .map_err(|error| format!("the Wayland desktop does not answer: {error}"))?;
        Ok(Desktop { queue, state })
    }

    /// Shows the guests' windows until the guests are gone or the desktop is.
    pub fn run(mut self, inside: &Inside) -> Result<(), String> {
        let error = |error: &dyn std::fmt::Display| format!("the Wayland desktop is gone: {error}");
        while !self.state.ended {
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(|e| error(&e))?;
            for event in inside.events.try_iter() {
                self.state.event(event);
            }
            self.state.connection.flush().map_err(|e| error(&e))?;
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let mut waits =
                [guard.connection_fd().as_raw_fd(), inside.bell.as_raw_fd()].map(|fd| {
                    libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    }
                });
            // SAFETY: two entries, which outlive the call.
            let woken = unsafe { libc::poll(waits.as_mut_ptr(), 2, -1) };
            if woken < 0 {
                let why = io::Error::last_os_error();
                if why.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error(&why));
            }
            if waits[0].revents != 0 {
                match guard.read() {
                    Ok(_) => {}
                    Err(wayland_client::backend::WaylandError::Io(why))
                        if why.kind() == io::ErrorKind::WouldBlock => {}
                    Err(why) => return Err(error(&why)),
                }
            } else {
                drop(guard);
            }
            if waits[1].revents != 0 {
                let mut count = [0u8; 8];
                // Emptied before the events are taken, so none is left without a ring.
                let _ = io::Read::read(&mut &*inside.bell, &mut count);
            }
        }
        Ok(())
    }
}

impl State {
    fn event(&mut self, event: Event) {
        match event {
            Event::Guest(GuestEvent::Refused) => {}
            Event::Guest(GuestEvent::Up(guest)) => self.guest_up(guest),
            Event::Guest(GuestEvent::Said(guest, body)) => self.said(guest, body),
            Event::Guest(GuestEvent::Gone(guest)) => self.guest_gone(guest),
            Event::Buffer(event) => self.buffer(event),
            Event::Files(listed) => self.files_listed(listed),
            Event::Dark(dark) => self.look_changed(dark),
            Event::End => self.ended = true,
        }
    }

    pub(super) fn tell(&self, guest: u32, body: Body) {
        if let Some(peer) = self.peers.get(&guest) {
            peer.guest.tell(body);
        }
    }

    fn guest_up(&mut self, guest: Guest) {
        let formats = (self.formats.iter())
            .map(|&(fourcc, modifier)| BufferFormat { fourcc, modifier })
            .collect();
        guest.tell(Body::BufferFormats(BufferFormats { formats }));
        guest.tell(Body::Monitors(self.monitors()));
        if let Some(layout) = self.seat.layout.clone() {
            guest.tell(Body::KeyboardLayout(layout));
        }
        self.clips.clips.guest_up(guest.clone());
        self.peers.insert(
            guest.id,
            Peer {
                guest,
                apps: HashMap::new(),
            },
        );
    }

    fn guest_gone(&mut self, guest: u32) {
        self.peers.remove(&guest);
        let its: Vec<u32> = self
            .windows
            .iter()
            .filter(|(_, window)| window.guest == guest)
            .map(|(number, _)| *number)
            .collect();
        for number in its {
            self.close_window(number);
        }
        self.clips_guest_gone(guest);
    }

    fn said(&mut self, guest: u32, body: Body) {
        let window = |state: &State, id: i32| state.numbers.get(&(guest, id)).copied();
        match body {
            Body::WindowUpdated(now) => self.window_updated(guest, now),
            Body::WindowRemoved(gone) => {
                if let Some(number) = window(self, gone.task_id) {
                    self.close_window(number);
                }
            }
            Body::WindowCall(call) => {
                if let (Some(number), Some(call)) = (window(self, call.window_id), call.call) {
                    self.window_call(number, call);
                }
            }
            Body::WindowCursor(cursor) => {
                if let Some(number) = window(self, cursor.window_id) {
                    self.window_cursor(number, cursor);
                }
            }
            Body::AppDescribed(app) => self.app_described(guest, app),
            Body::ImeCursor(cursor) => {
                if let Some(number) = window(self, cursor.task_id) {
                    self.field_moved(number, cursor);
                }
            }
            Body::ImeEditor(editor) => {
                if let Some(number) = window(self, editor.task_id) {
                    self.field_changed(number, &editor);
                }
            }
            Body::PointerCapture(capture) => {
                if let Some(number) = window(self, capture.task_id) {
                    self.capture(number, capture.captured);
                }
            }
            Body::ClipOffer(offer) => self.guest_offers(guest, offer),
            Body::ClipRead(read) => self.guest_reads(guest, read),
            Body::ClipData(data) => self.clips.clips.guest_gives(guest, data),
            Body::DragStep(step) => self.guest_drags(guest, step),
            // The frames name their window themselves, and the rest is what this side says.
            _ => {}
        }
    }

    fn monitors(&self) -> Monitors {
        Monitors {
            monitors: self
                .outputs
                .values()
                .filter(|output| output.pixels.0 > 0)
                .enumerate()
                // A Wayland desktop has no main monitor to tell; the first is as good as any.
                .map(|(at, output)| output.monitor(at == 0))
                .collect(),
            host_places_popups: true,
        }
    }

    fn tell_monitors(&self) {
        let monitors = self.monitors();
        if monitors.monitors.is_empty() {
            return;
        }
        for peer in self.peers.values() {
            peer.guest.tell(Body::Monitors(monitors.clone()));
        }
    }

    fn add_output(&mut self, registry: &WlRegistry, name: u32, version: u32) {
        let output = registry.bind::<WlOutput, _, _>(name, version.min(4), &self.qh, name);
        let about = (self.globals.outputs.as_ref())
            .map(|manager| manager.get_xdg_output(&output, &self.qh, name));
        self.outputs.insert(
            name,
            Output {
                output: Some(output),
                about,
                name: format!("monitor-{name}"),
                ..Default::default()
            },
        );
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                state.add_output(registry, name, version);
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(gone) = state.outputs.remove(&name) {
                    if let Some(about) = gone.about {
                        about.destroy();
                    }
                    if let Some(output) = gone.output.filter(|output| output.version() >= 3) {
                        output.release();
                    }
                    state.tell_monitors();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(name) else {
            return;
        };
        match event {
            wl_output::Event::Geometry { transform, .. } => {
                use wl_output::Transform;
                output.turned = matches!(
                    transform,
                    WEnum::Value(
                        Transform::_90
                            | Transform::_270
                            | Transform::Flipped90
                            | Transform::Flipped270
                    )
                );
            }
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                refresh,
            } if flags.contains(wl_output::Mode::Current) => {
                output.pixels = (width, height);
                output.refresh = refresh;
            }
            wl_output::Event::Scale { factor } => output.scale = factor,
            wl_output::Event::Name { name } => output.name = name,
            wl_output::Event::Done => state.tell_monitors(),
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        about: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(name) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => output.place = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => output.size = (width, height),
            // From version 3 on the output's own `done` says it.
            zxdg_output_v1::Event::Done if about.version() < 3 => state.tell_monitors(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpLinuxDmabufV1,
        event: zwp_linux_dmabuf_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_linux_dmabuf_v1::Event::Modifier {
            format,
            modifier_hi,
            modifier_lo,
        } = event
        {
            let modifier = u64::from(modifier_hi) << 32 | u64::from(modifier_lo);
            state.formats.insert((format, modifier));
        }
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        shell: &XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}

impl Dispatch<WpPresentation, ()> for State {
    fn event(
        state: &mut Self,
        _: &WpPresentation,
        event: wp_presentation::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            state.clock = Some(clk_id);
        }
    }
}

impl Dispatch<XdgToplevelIconManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &XdgToplevelIconManagerV1,
        event: xdg_toplevel_icon_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel_icon_manager_v1::Event::IconSize { size } = event {
            state.icon_side = state.icon_side.max(size.clamp(0, 256) as u32);
        }
    }
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlSubcompositor);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WpViewporter);
delegate_noop!(State: ignore WpFractionalScaleManagerV1);
delegate_noop!(State: ignore ZxdgDecorationManagerV1);
delegate_noop!(State: ignore XdgActivationV1);
delegate_noop!(State: ignore ZxdgOutputManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr4_a_monitors_scale_is_its_pixels_over_the_desktops_units() {
        let output = Output {
            name: "DP-1".into(),
            pixels: (2880, 1800),
            scale: 2,
            size: (1920, 1200),
            place: (1920, 0),
            ..Default::default()
        };
        let monitor = output.monitor(true);
        assert_eq!(monitor.scale_120, 180);
        assert_eq!(monitor.area.unwrap().left, 2880);
        let turned = Output {
            turned: true,
            size: (1200, 1920),
            ..output
        };
        let area = turned.monitor(false).area.unwrap();
        assert_eq!((area.right - area.left, area.bottom), (1800, 2880));
    }
}
