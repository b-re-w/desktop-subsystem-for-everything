//! The desktop's clipboard, primary selection and drags, and the guests' parts in them.
//!
//! What a guest holds is offered to the desktop, and read from the guest when a program pastes.
//! What another program holds is offered to every guest. An offer of this process's own that
//! comes back from the desktop is known by a format only it has.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};

use dsl_windows_protocol::types::envelope::Body;
use dsl_windows_protocol::types::{
    clip_read::What, drag_step::Step, ClipData, ClipKind, ClipOffer, ClipRead, DragAction,
    DragOver, DragStep,
};
use dsl_windows_protocol::CLIP_PIECE;
use dsx_window::compositor::wayland::{drag_files, dropped_files};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_seat::WlSeat,
    wl_surface::WlSurface,
};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use super::super::clips::{ClipReader, Clips, Do, HostRead, Offer, FILES};
use super::super::guests::Guest;
use super::window::{units, Is};
use super::{Event, State};

/// Where the files a guest gives go until a program of the host has them.
const NAMESPACE: &str = "dsl";

/// The formats an offer names, as they come one by one.
type Names = Arc<Mutex<Vec<String>>>;

/// The files of an offer of the host's, whose list was read.
pub struct Listed {
    kind: ClipKind,
    /// Which offer of its kind it is.
    turn: u32,
    names: Vec<String>,
    files: Vec<PathBuf>,
}

#[derive(Clone)]
enum HostOffer {
    Data(WlDataOffer),
    Primary(ZwpPrimarySelectionOfferV1),
}

impl HostOffer {
    fn receive(&self, name: &str, into: &File) {
        match self {
            HostOffer::Data(offer) => offer.receive(name.to_owned(), into.as_fd()),
            HostOffer::Primary(offer) => offer.receive(name.to_owned(), into.as_fd()),
        }
    }

    fn destroy(&self) {
        match self {
            HostOffer::Data(offer) => offer.destroy(),
            HostOffer::Primary(offer) => offer.destroy(),
        }
    }
}

/// What a source of this process's offers.
struct Given {
    kind: ClipKind,
    number: u32,
    offer: Offer,
    /// Where the files are on the host, once a program asked for them.
    files: Arc<Mutex<Vec<PathBuf>>>,
}

type Source = Arc<Given>;

/// A drag over this process's windows.
struct Over {
    offer: Option<HostOffer>,
    names: Vec<String>,
    /// It is a guest's own, that comes back.
    ours: bool,
    serial: u32,
    window: Option<u32>,
    at: (f64, f64),
    /// The guests may be told of it: its files are known.
    ready: bool,
    dropped: bool,
    /// The guest it was told to last, and its number there.
    told: Option<(u32, u32)>,
}

pub struct Desk {
    pub clips: Clips,
    manager: Option<WlDataDeviceManager>,
    device: Option<WlDataDevice>,
    primaries: Option<ZwpPrimarySelectionDeviceManagerV1>,
    primary: Option<ZwpPrimarySelectionDeviceV1>,
    /// The format that marks this process's own offers.
    mark: String,
    /// What the desktop holds, by kind.
    held: HashMap<ClipKind, HostOffer>,
    turns: u32,
    turn: HashMap<ClipKind, u32>,
    source: Option<WlDataSource>,
    primary_source: Option<ZwpPrimarySelectionSourceV1>,
    /// The drag an app began, and what shows of it.
    drag: Option<(WlDataSource, Option<(WlSurface, WpViewport)>)>,
    /// What a drop of it would do, as the desktop last said.
    drag_does: DragAction,
    over: Option<Over>,
    /// The reads of the guests that go on: how much each asked for next.
    reads: HashMap<(u32, u32), Reading>,
}

/// A read of a guest's, which a thread serves for as long as it is there.
struct Reading {
    asks: Sender<u32>,
    there: Weak<()>,
}

impl Desk {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<State>, seat: Option<&WlSeat>) -> Desk {
        let manager: Option<WlDataDeviceManager> = globals.bind(qh, 3..=3, ()).ok();
        let primaries: Option<ZwpPrimarySelectionDeviceManagerV1> =
            globals.bind(qh, 1..=1, ()).ok();
        Desk {
            clips: Clips::default(),
            device: (manager.as_ref().zip(seat))
                .map(|(manager, seat)| manager.get_data_device(seat, qh, ())),
            primary: (primaries.as_ref().zip(seat))
                .map(|(manager, seat)| manager.get_device(seat, qh, ())),
            manager,
            primaries,
            mark: format!("application/x-dsl-offer-{}", std::process::id()),
            held: HashMap::new(),
            turns: 0,
            turn: HashMap::new(),
            source: None,
            primary_source: None,
            drag: None,
            drag_does: DragAction::None,
            over: None,
            reads: HashMap::new(),
        }
    }

    /// Whether an app of a guest drags something now.
    pub fn drags(&self) -> bool {
        self.drag.is_some()
    }
}

/// A pipe: the end that is read and the one that is written.
fn pipe() -> io::Result<(File, File)> {
    let mut ends = [0; 2];
    // SAFETY: writes the two descriptors, which are nobody else's.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: made just now.
    let end = |raw| File::from(unsafe { OwnedFd::from_raw_fd(raw) });
    Ok((end(ends[0]), end(ends[1])))
}

/// The longest list of files that is read.
const LONGEST_LIST: u64 = 1 << 20;

/// Gives `from` to a guest, as much at a time as it asks for.
fn give(guest: &Guest, request: u32, from: io::Result<impl Read>, asked: &Receiver<u32>) {
    let answer = |data: Vec<u8>, end: bool, error: String| {
        guest.tell(Body::ClipData(ClipData {
            request_id: request,
            data: data.into(),
            end,
            error,
        }));
    };
    let mut from = match from {
        Ok(from) => from,
        Err(error) => return answer(Vec::new(), true, error.to_string()),
    };
    while let Ok(length) = asked.recv() {
        let length = length.min(CLIP_PIECE);
        if length == 0 {
            return;
        }
        let mut piece = Vec::new();
        match from
            .by_ref()
            .take(u64::from(length))
            .read_to_end(&mut piece)
        {
            Ok(count) => {
                let end = count < length as usize;
                answer(piece, end, String::new());
                if end {
                    return;
                }
            }
            Err(error) => return answer(Vec::new(), true, error.to_string()),
        }
    }
}

fn open(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    if file.metadata()?.is_dir() {
        return Err(io::Error::other("a folder cannot be read as a file"));
    }
    Ok(file)
}

/// The name a guest gave a file, as one of the host's folder.
fn file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| *c != '/' && !c.is_control())
        .collect();
    match name.as_str() {
        "" | "." | ".." => "file".to_owned(),
        _ => name,
    }
}

/// A place in `folder` for `name` that no file has yet.
fn free_place(folder: &Path, name: &str) -> PathBuf {
    let (stem, ending) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    std::iter::once(folder.join(name))
        .chain((2..).map(|n| folder.join(format!("{stem} ({n}){ending}"))))
        .find(|place| !place.exists())
        .unwrap_or_else(|| folder.join(name))
}

/// Copies the files a guest gives to the host. All of them, or none.
fn bring(number: u32, files: Vec<(String, ClipReader)>) -> io::Result<Vec<PathBuf>> {
    let folder = drag_files::drag_folder(&drag_files::drags_root(NAMESPACE), number)?;
    let copied = files
        .into_iter()
        .map(|(name, mut reader)| {
            let place = free_place(&folder, &file_name(&name));
            io::copy(&mut reader, &mut File::create(&place)?)?;
            Ok(place)
        })
        .collect::<io::Result<Vec<PathBuf>>>();
    if copied.is_err() {
        let _ = std::fs::remove_dir_all(&folder);
    }
    copied
}

/// Whether a drop would do anything, as the desktop counts what a guest answers.
fn wayland_action(action: DragAction) -> DndAction {
    match action {
        DragAction::Move => DndAction::Move,
        DragAction::Copy | DragAction::Ask => DndAction::Copy,
        DragAction::None | DragAction::Unspecified => DndAction::empty(),
    }
}

impl State {
    pub(super) fn clips_guest_gone(&mut self, guest: u32) {
        self.clips.reads.retain(|(reader, _), _| *reader != guest);
        for kind in self.clips.clips.guest_gone(guest) {
            self.clip_cleared(kind);
        }
    }

    fn clip_cleared(&mut self, kind: ClipKind) {
        let serial = self.seat.serial;
        match kind {
            ClipKind::Clipboard => {
                if let (Some(source), Some(device)) = (self.clips.source.take(), &self.clips.device)
                {
                    device.set_selection(None, serial);
                    source.destroy();
                }
            }
            ClipKind::Primary => {
                if let (Some(source), Some(device)) =
                    (self.clips.primary_source.take(), &self.clips.primary)
                {
                    device.set_selection(None, serial);
                    source.destroy();
                }
            }
            ClipKind::Drag => self.end_drag(),
            ClipKind::Unspecified => {}
        }
    }

    fn end_drag(&mut self) {
        if let Some((source, icon)) = self.clips.drag.take() {
            // Destroying the source ends a drag that goes on.
            source.destroy();
            if let Some((surface, viewport)) = icon {
                viewport.destroy();
                surface.destroy();
            }
        }
    }

    pub(super) fn guest_offers(&mut self, guest: u32, offer: ClipOffer) {
        match self.clips.clips.guest_offers(guest, offer) {
            Do::Offer(kind, number, offer) => self.offer_to_desktop(guest, kind, number, offer),
            Do::Clear(kind) => self.clip_cleared(kind),
            Do::Nothing | Do::Read { .. } => {}
        }
    }

    fn offer_to_desktop(&mut self, guest: u32, kind: ClipKind, number: u32, offer: Offer) {
        let given: Source = Arc::new(Given {
            kind,
            number,
            offer,
            files: Arc::default(),
        });
        let mut names = given.offer.mime_types.clone();
        names.push(self.clips.mark.clone());
        let serial = self.seat.serial;
        if kind == ClipKind::Primary {
            let (Some(manager), Some(device)) = (&self.clips.primaries, &self.clips.primary) else {
                return;
            };
            let source = manager.create_source(&self.qh, given);
            names.into_iter().for_each(|name| source.offer(name));
            device.set_selection(Some(&source), serial);
            if let Some(old) = self.clips.primary_source.replace(source) {
                old.destroy();
            }
            return;
        }
        let (Some(manager), Some(device)) = (&self.clips.manager, &self.clips.device) else {
            return;
        };
        let source = manager.create_data_source(&self.qh, Arc::clone(&given));
        names.into_iter().for_each(|name| source.offer(name));
        if kind == ClipKind::Clipboard {
            device.set_selection(Some(&source), serial);
            if let Some(old) = self.clips.source.replace(source) {
                old.destroy();
            }
            return;
        }
        // The drag goes on from the press the app began it with.
        let from = (self.seat.pressed_in)
            .and_then(|number| self.windows.get(&number))
            .filter(|window| window.guest == guest);
        let Some(from) = from else {
            source.destroy();
            return;
        };
        source.set_actions(DndAction::Copy | DndAction::Move);
        let icon = given.offer.icon.as_ref().and_then(|image| {
            let picture = self.drawn(image)?;
            let surface = self
                .globals
                .compositor
                .create_surface(&self.qh, Is::Picture);
            let viewport = (self.globals.viewporter).get_viewport(&surface, &self.qh, ());
            Some((image, picture, surface, viewport))
        });
        let shown = icon.as_ref().map(|(_, _, surface, _)| surface);
        device.start_drag(Some(&source), &from.surface, shown, self.seat.press);
        let scale = from.scale;
        let icon = icon.map(|(image, picture, surface, viewport)| {
            viewport.set_destination(
                units(image.width, scale).max(1),
                units(image.height, scale).max(1),
            );
            let hot = |pixels: i32| -units(pixels.max(0) as u32, scale);
            let (left, top) = (hot(image.hot_x), hot(image.hot_y));
            if surface.version() >= 5 {
                surface.attach(Some(&picture), 0, 0);
                surface.offset(left, top);
            } else {
                surface.attach(Some(&picture), left, top);
            }
            surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            surface.commit();
            (surface, viewport)
        });
        self.end_drag();
        self.clips.drag = Some((source, icon));
        self.clips.drag_does = DragAction::None;
    }

    /// Something of the desktop's own is held as `kind` now.
    fn host_offers(&mut self, kind: ClipKind, offer: Option<(HostOffer, Vec<String>)>) {
        self.clips.turns += 1;
        let turn = self.clips.turns;
        self.clips.turn.insert(kind, turn);
        let Some((offer, names)) = offer else {
            if let Some(old) = self.clips.held.remove(&kind) {
                old.destroy();
            }
            // What a guest holds is not the desktop's to take away here: its source says so.
            if self.clips.clips.holder(kind).is_none() {
                self.clips.clips.host_offers(kind, Vec::new(), Vec::new());
            }
            return;
        };
        let has_files = names.iter().any(|name| name == FILES);
        let list = has_files.then(pipe).and_then(Result::ok);
        if let Some((_, into)) = &list {
            offer.receive(FILES, into);
        }
        if let Some(old) = self.clips.held.insert(kind, offer) {
            old.destroy();
        }
        let Some((from, _)) = list else {
            self.files_listed(Listed {
                kind,
                turn,
                names,
                files: Vec::new(),
            });
            return;
        };
        // The guests are told of the files when their names are known.
        let door = self.door.clone();
        let _ = std::thread::Builder::new()
            .name("dsl-clip-files".into())
            .spawn(move || {
                let mut list = String::new();
                let files = match from.take(LONGEST_LIST).read_to_string(&mut list) {
                    Ok(_) => dropped_files::paths(&list),
                    Err(_) => Vec::new(),
                };
                door.send(Event::Files(Listed {
                    kind,
                    turn,
                    names,
                    files,
                }));
            });
    }

    pub(super) fn files_listed(&mut self, listed: Listed) {
        if self.clips.turn.get(&listed.kind) != Some(&listed.turn) {
            return;
        }
        (self.clips.clips).host_offers(listed.kind, listed.names, listed.files);
        if listed.kind == ClipKind::Drag {
            if let Some(over) = &mut self.clips.over {
                over.ready = true;
                self.drag_told();
            }
        }
    }

    pub(super) fn guest_reads(&mut self, guest: u32, read: ClipRead) {
        let at = (guest, read.request_id);
        if let Some(reading) = self.clips.reads.get(&at) {
            // A read that goes on; one that ended is asked for no more.
            if reading.asks.send(read.length).is_err() || read.length == 0 {
                self.clips.reads.remove(&at);
            }
            return;
        }
        let Do::Read { guest, read, what } = self.clips.clips.guest_reads(guest, read) else {
            return;
        };
        let Some(reader) = self.peers.get(&guest).map(|peer| peer.guest.clone()) else {
            return;
        };
        if read.length == 0 {
            return;
        }
        let (asks, asked) = channel();
        let _ = asks.send(read.length);
        let there = Arc::new(());
        (self.clips.reads).retain(|_, reading| reading.there.strong_count() > 0);
        let reading = Reading {
            asks,
            there: Arc::downgrade(&there),
        };
        self.clips.reads.insert(at, reading);
        let request = read.request_id;
        let kind = ClipKind::try_from(read.kind).unwrap_or_default();
        let from = match what {
            HostRead::File(path) => Err(path),
            HostRead::Format(name) => Ok(pipe().and_then(|(from, into)| {
                let offer = (self.clips.held.get(&kind))
                    .ok_or_else(|| io::Error::other("it is not held any more"))?;
                offer.receive(&name, &into);
                Ok(from)
            })),
        };
        let started = std::thread::Builder::new()
            .name("dsl-clip-give".into())
            .spawn(move || {
                let _there = there;
                match from {
                    Ok(from) => give(&reader, request, from, &asked),
                    Err(path) => give(&reader, request, open(&path), &asked),
                }
            });
        if started.is_err() {
            self.clips.reads.remove(&at);
        }
    }

    /// A program of the host reads `name` of what a guest holds.
    fn desktop_reads(&mut self, given: &Source, name: &str, into: OwnedFd) {
        if name == self.clips.mark {
            return;
        }
        let clips = &mut self.clips.clips;
        let files = &given.offer.files;
        let (kind, number) = (given.kind, given.number);
        if name != FILES || files.is_empty() {
            let what = What::MimeType(name.to_owned());
            let Some(mut reader) = clips.host_reads(kind, number, what) else {
                return;
            };
            let _ = std::thread::Builder::new()
                .name("dsl-clip-take".into())
                .spawn(move || {
                    // A program that stops reading, or a guest that ends, ends the copy.
                    let _ = io::copy(&mut reader, &mut File::from(into));
                });
            return;
        }
        let readers: Option<Vec<(String, ClipReader)>> = (files.iter().enumerate())
            .map(|(at, file)| {
                let reader = clips.host_reads(kind, number, What::File(at as u32))?;
                Some((file.name.clone(), reader))
            })
            .collect();
        let Some(readers) = readers else { return };
        let given = Arc::clone(given);
        let _ = std::thread::Builder::new()
            .name("dsl-clip-take".into())
            .spawn(move || {
                // A program asks more than once; the files are copied once.
                let mut copied = (given.files.lock()).unwrap_or_else(|broken| broken.into_inner());
                if copied.is_empty() || copied.iter().any(|file| !file.exists()) {
                    match bring(given.number, readers) {
                        Ok(files) => *copied = files,
                        Err(error) => {
                            eprintln!("dsl-hostd: files of a distribution do not come: {error}");
                            return;
                        }
                    }
                }
                let list = drag_files::uri_list(&copied);
                let _ = File::from(into).write_all(list.as_bytes());
            });
    }

    /// Tells the guest the drag is over where it is now.
    fn drag_told(&mut self) {
        let Some(over) = &self.clips.over else { return };
        if !over.ready {
            return;
        }
        let place = over.window.and_then(|number| {
            let window = self.windows.get(&number)?;
            let scale = f64::from(window.scale) / 120.0;
            Some((window.guest, window.id, scale))
        });
        let before = over.told;
        if let Some((guest, offer_id)) = before {
            if place.map(|(guest, _, _)| guest) != Some(guest) {
                self.tell_step(guest, offer_id, Step::Left(true));
                if let Some(over) = &mut self.clips.over {
                    over.told = None;
                }
            }
        }
        let Some((guest, window_id, scale)) = place else {
            return;
        };
        let offer_id = match before.filter(|(told, _)| *told == guest) {
            Some((_, offer_id)) => offer_id,
            None => match self.clips.clips.show(ClipKind::Drag, guest) {
                Some(offer_id) => offer_id,
                None => return,
            },
        };
        let Some(over) = &mut self.clips.over else {
            return;
        };
        over.told = Some((guest, offer_id));
        let (at, dropped) = (over.at, over.dropped);
        let step = Step::Over(DragOver {
            window_id,
            x: (at.0 * scale) as f32,
            y: (at.1 * scale) as f32,
            actions: 1 << DragAction::Copy as u32 | 1 << DragAction::Move as u32,
        });
        self.tell_step(guest, offer_id, step);
        if dropped {
            self.tell_step(guest, offer_id, Step::Dropped(true));
        }
    }

    fn tell_step(&self, guest: u32, offer_id: u32, step: Step) {
        self.tell(
            guest,
            Body::DragStep(DragStep {
                offer_id,
                step: Some(step),
            }),
        );
    }

    /// A guest answers a drag over its windows.
    pub(super) fn guest_drags(&mut self, guest: u32, step: DragStep) {
        let Some(over) = &self.clips.over else { return };
        if over.told != Some((guest, step.offer_id)) {
            return;
        }
        let Some(HostOffer::Data(offer)) = over.offer.clone() else {
            return;
        };
        match step.step {
            Some(Step::Accepts(action)) if !over.dropped => {
                let action = wayland_action(DragAction::try_from(action).unwrap_or_default());
                let name = over.names.first().filter(|_| !action.is_empty());
                offer.accept(over.serial, name.cloned());
                offer.set_actions(action, action);
            }
            Some(Step::Finished(action)) => {
                let action = DragAction::try_from(action).unwrap_or_default();
                if over.dropped && !wayland_action(action).is_empty() {
                    offer.finish();
                }
                self.drag_over();
            }
            _ => {}
        }
    }

    /// The drag over the windows is done with.
    fn drag_over(&mut self) {
        let Some(over) = self.clips.over.take() else {
            return;
        };
        if !over.ours {
            self.host_offers(ClipKind::Drag, None);
        }
        if let Some(offer) = over.offer {
            // The desktop's own offer went with `host_offers`.
            if over.ours {
                offer.destroy();
            }
        }
    }

    /// What the program an app's drag was dropped on did, or that nobody took it.
    fn drag_ended(&mut self, action: DragAction) {
        if let Some((guest, number)) = self.clips.clips.holder(ClipKind::Drag) {
            self.tell_step(guest, number, Step::Finished(action as i32));
        }
        self.end_drag();
    }
}

impl Dispatch<WlDataOffer, Names> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        names: &Names,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (wl_data_offer::Event::Offer { mime_type }, Ok(mut names)) = (event, names.lock()) {
            names.push(mime_type);
        }
    }
}

impl Dispatch<ZwpPrimarySelectionOfferV1, Names> for State {
    fn event(
        _: &mut Self,
        _: &ZwpPrimarySelectionOfferV1,
        event: zwp_primary_selection_offer_v1::Event,
        names: &Names,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (zwp_primary_selection_offer_v1::Event::Offer { mime_type }, Ok(mut names)) =
            (event, names.lock())
        {
            names.push(mime_type);
        }
    }
}

fn named(names: Option<&Names>) -> Vec<String> {
    names
        .and_then(|names| Some(names.lock().ok()?.clone()))
        .unwrap_or_default()
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event;
        match event {
            Event::Selection { id } => {
                let offer = id.map(|id| (named(id.data::<Names>()), id));
                match offer {
                    Some((names, id)) if names.contains(&state.clips.mark) => id.destroy(),
                    Some((names, id)) => {
                        state.host_offers(ClipKind::Clipboard, Some((HostOffer::Data(id), names)))
                    }
                    None => state.host_offers(ClipKind::Clipboard, None),
                }
            }
            Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                let names = named(id.as_ref().and_then(|id| id.data::<Names>()));
                let ours = names.contains(&state.clips.mark);
                let window = match surface.data::<Is>() {
                    Some(Is::Window(number)) => Some(*number),
                    _ => None,
                };
                state.clips.over = Some(Over {
                    offer: id.clone().map(HostOffer::Data),
                    names: names.clone(),
                    ours,
                    serial,
                    window,
                    at: (x, y),
                    ready: ours,
                    dropped: false,
                    told: None,
                });
                match id {
                    Some(id) if !ours => {
                        state.host_offers(ClipKind::Drag, Some((HostOffer::Data(id), names)));
                    }
                    Some(id) => {
                        // Its own guest carries out what is dropped, and says no more of it.
                        id.accept(serial, Some(state.clips.mark.clone()));
                        id.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
                        state.drag_told();
                    }
                    None => {}
                }
            }
            Event::Motion { x, y, .. } => {
                if let Some(over) = &mut state.clips.over {
                    over.at = (x, y);
                }
                state.drag_told();
            }
            Event::Leave => {
                // After a drop the guest still reads what it was given.
                if state.clips.over.as_ref().is_some_and(|over| !over.dropped) {
                    if let Some(over) = &mut state.clips.over {
                        over.window = None;
                    }
                    state.drag_told();
                    state.drag_over();
                }
            }
            Event::Drop => state.dropped(),
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Names::default()),
    ]);
}

impl State {
    fn dropped(&mut self) {
        let Some(over) = &mut self.clips.over else {
            return;
        };
        over.dropped = true;
        let at_home = match (over.ours, over.told) {
            (true, Some((guest, _))) => {
                (self.clips.clips.holder(ClipKind::Drag)).is_some_and(|(holder, _)| holder == guest)
            }
            _ => false,
        };
        let Some((guest, offer_id)) = over.told else {
            // The files are not named yet; the drop is told with them.
            if over.window.is_none() {
                self.drag_over();
            }
            return;
        };
        self.tell_step(guest, offer_id, Step::Dropped(true));
        if at_home {
            // The app and its own compositor do the rest between them.
            if let Some(Over {
                offer: Some(HostOffer::Data(offer)),
                ..
            }) = &self.clips.over
            {
                offer.finish();
            }
            self.drag_over();
            self.end_drag();
        }
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zwp_primary_selection_device_v1::Event::Selection { id } = event else {
            return;
        };
        match id.map(|id| (named(id.data::<Names>()), id)) {
            Some((names, id)) if names.contains(&state.clips.mark) => id.destroy(),
            Some((names, id)) => {
                state.host_offers(ClipKind::Primary, Some((HostOffer::Primary(id), names)))
            }
            None => state.host_offers(ClipKind::Primary, None),
        }
    }

    event_created_child!(State, ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE =>
            (ZwpPrimarySelectionOfferV1, Names::default()),
    ]);
}

impl Dispatch<WlDataSource, Source> for State {
    fn event(
        state: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        given: &Source,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_source::Event;
        match event {
            Event::Send { mime_type, fd } => state.desktop_reads(given, &mime_type, fd),
            Event::Cancelled if given.kind == ClipKind::Drag => {
                let its = (state.clips.drag.as_ref()).is_some_and(|(drag, _)| drag == source);
                if its {
                    state.drag_ended(DragAction::None);
                }
            }
            Event::Cancelled => {
                if state.clips.source.as_ref() == Some(source) {
                    state.clips.source = None;
                    // Another program holds it; what, the desktop says when a window has the keys.
                    let clips = &mut state.clips.clips;
                    clips.host_offers(ClipKind::Clipboard, Vec::new(), Vec::new());
                }
                source.destroy();
            }
            Event::DndFinished => {
                let its = (state.clips.drag.as_ref()).is_some_and(|(drag, _)| drag == source);
                if its {
                    state.drag_ended(state.clips.drag_does);
                }
            }
            Event::Action {
                dnd_action: WEnum::Value(action),
            } if given.kind == ClipKind::Drag => {
                state.clips.drag_does = if action.contains(DndAction::Move) {
                    DragAction::Move
                } else if action.contains(DndAction::Copy) {
                    DragAction::Copy
                } else {
                    DragAction::None
                };
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Source> for State {
    fn event(
        state: &mut Self,
        source: &ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        given: &Source,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_primary_selection_source_v1::Event;
        match event {
            Event::Send { mime_type, fd } => state.desktop_reads(given, &mime_type, fd),
            Event::Cancelled => {
                if state.clips.primary_source.as_ref() == Some(source) {
                    state.clips.primary_source = None;
                    let clips = &mut state.clips.clips;
                    clips.host_offers(ClipKind::Primary, Vec::new(), Vec::new());
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WlDataDeviceManager);
delegate_noop!(State: ignore ZwpPrimarySelectionDeviceManagerV1);

#[cfg(test)]
mod tests {
    use super::super::super::guests::tests::listening;
    use super::*;

    #[test]
    fn lfr5_a_guest_is_given_as_much_as_it_asks_for() {
        let (guest, told) = listening(1);
        let (asks, asked) = channel();
        for length in [4, 4, 4] {
            asks.send(length).unwrap();
        }
        give(&guest, 7, Ok(&b"notebook"[..]), &asked);
        let pieces: Vec<(Vec<u8>, bool)> = std::iter::from_fn(|| told.try_recv().ok())
            .map(|body| match body {
                Body::ClipData(data) => (data.data.to_vec(), data.end),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            pieces,
            [
                (b"note".to_vec(), false),
                (b"book".to_vec(), false),
                (Vec::new(), true)
            ]
        );
    }

    #[test]
    fn lfr5_a_file_that_is_not_there_says_so() {
        let (guest, told) = listening(1);
        let (_asks, asked) = channel();
        give(&guest, 7, open(Path::new("/no/such/file")), &asked);
        assert!(
            matches!(told.try_recv(), Ok(Body::ClipData(data)) if data.end && !data.error.is_empty())
        );
        assert!(open(Path::new("/")).is_err());
    }

    #[test]
    fn lfr5_a_guests_file_never_leaves_its_folder() {
        // Without its slashes it is one name, whatever else is in it.
        assert_eq!(file_name("../../.bashrc"), ".....bashrc");
        assert_eq!(file_name(".."), "file");
        assert_eq!(file_name("../"), "file");
        assert_eq!(file_name("/./"), "file");
        assert_eq!(file_name("a\nb.txt"), "ab.txt");
        let folder = Path::new("/drag");
        for name in ["../../.bashrc", "/etc/passwd", "..", "../", "", "a/../../b"] {
            let place = free_place(folder, &file_name(name));
            assert_eq!(place.parent(), Some(folder), "{name:?}: {place:?}");
            assert!(place.file_name().is_some(), "{name:?}: {place:?}");
        }
    }
}
