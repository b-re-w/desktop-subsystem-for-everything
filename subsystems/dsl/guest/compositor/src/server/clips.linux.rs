//! The clipboard, the primary selection and drags, between the apps (Wayland's and X11's) and
//! the host. Nothing is copied until somebody pastes: an offer says only what there is, and its
//! content goes over in pieces, each once the one before was taken.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use dsl_windows_protocol::types::envelope::Body;
use dsl_windows_protocol::types::{
    clip_read::What, drag_step::Step, ClipData, ClipFile, ClipKind, ClipOffer, ClipRead,
    DragAction, DragStep,
};
use dsl_windows_protocol::CLIP_PIECE;
use smithay::input::pointer::{GrabStartData, MotionEvent};
use smithay::input::Seat;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction, RegistrationToken};
use smithay::reexports::wayland_server::protocol::wl_data_device_manager::DndAction;
use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::selection::data_device::{
    clear_data_device_selection, request_data_device_client_selection, set_data_device_selection,
    start_dnd, with_source_metadata, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState,
    ServerDndGrabHandler, SourceMetadata,
};
use smithay::wayland::selection::primary_selection::{
    clear_primary_selection, request_primary_client_selection, set_primary_selection,
    PrimarySelectionHandler, PrimarySelectionState,
};
use smithay::wayland::selection::{SelectionHandler, SelectionSource, SelectionTarget};

use super::input::now;
use super::State;
use crate::clips::{address, for_apps, for_host, local_files, source_name, FILES};

/// Who has a selection the apps see that no Wayland app has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    Host,
    X11,
}

/// Where an app's offer to the host is read from.
#[derive(Debug, Clone)]
enum Source {
    Wayland(SelectionTarget),
    X11(SelectionTarget),
    Drag(WlDataSource),
}

/// What an app offers the host.
struct Offered {
    id: u32,
    source: Source,
    /// The names the app itself gave.
    names: Vec<String>,
    files: Vec<PathBuf>,
}

/// A pipe an app writes a clip into, which the host reads.
struct Reading {
    pipe: File,
    /// The piece the host waits for.
    wanted: usize,
    waiting: Option<RegistrationToken>,
}

/// A pipe an app reads what the host has from.
struct Writing {
    pipe: File,
    /// What came and did not fit yet.
    left: Vec<u8>,
    offset: u64,
    ended: bool,
    kind: ClipKind,
    offer: u32,
    mime: String,
}

/// Files the host has that this guest cannot reach by a path, being copied before the app that
/// pastes is given their addresses.
struct Fetching {
    pipe: File,
    kind: ClipKind,
    offer: u32,
    /// Those still to come, by their place in the offer, and where they go.
    left: VecDeque<(u32, PathBuf)>,
    now: Option<File>,
    offset: u64,
}

#[derive(Default)]
pub struct Clips {
    offered: HashMap<ClipKind, Offered>,
    next_offer: u32,
    /// The host's offers.
    host: HashMap<ClipKind, ClipOffer>,
    next_read: u32,
    reading: HashMap<u32, Reading>,
    writing: HashMap<u32, Writing>,
    fetching: HashMap<u32, Fetching>,
    /// A drag of the host's is over the apps.
    host_drag: Option<u32>,
    /// What an app shows of what it drags.
    icon: Option<WlSurface>,
    /// What the app under it would do.
    accepts: DragAction,
}

fn kind_of(target: SelectionTarget) -> ClipKind {
    match target {
        SelectionTarget::Clipboard => ClipKind::Clipboard,
        SelectionTarget::Primary => ClipKind::Primary,
    }
}

fn pipe() -> io::Result<(File, OwnedFd)> {
    let mut ends = [0; 2];
    // SAFETY: the call fills the two descriptors it is given room for.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both were made just now and are nobody else's.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    wait_never(&read)?;
    Ok((File::from(read), write))
}

/// Has reads and writes of a pipe return at once.
fn wait_never(pipe: &impl AsFd) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let fd = pipe.as_fd().as_raw_fd();
    // SAFETY: plain calls on an open descriptor.
    let done = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) >= 0
    };
    if done {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn wayland_actions(bits: u32) -> DndAction {
    let has = |action: DragAction| bits & (1 << action as u32) != 0;
    let mut actions = DndAction::empty();
    actions.set(DndAction::Copy, has(DragAction::Copy));
    actions.set(DndAction::Move, has(DragAction::Move));
    actions.set(DndAction::Ask, has(DragAction::Ask));
    actions
}

fn drag_action(action: DndAction) -> DragAction {
    if action.contains(DndAction::Copy) {
        DragAction::Copy
    } else if action.contains(DndAction::Move) {
        DragAction::Move
    } else if action.contains(DndAction::Ask) {
        DragAction::Ask
    } else {
        DragAction::None
    }
}

/// Where the host's files are kept that an app pasted and that have no path in this guest.
fn fetched() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("dsl-clips")
}

impl State {
    /// Another window manager answers, or none: what was read of the last one ends, and what
    /// the apps hold is offered to the new one.
    pub fn clips_restarted(&mut self) {
        self.clips.writing.clear();
        self.clips.fetching.clear();
        for (_, reading) in self.clips.reading.drain() {
            if let Some(token) = reading.waiting {
                self.handle.remove(token);
            }
        }
        if self.clips.host_drag.is_some() {
            self.end_host_drag();
        }
        for kind in [ClipKind::Clipboard, ClipKind::Primary] {
            if self.clips.host.remove(&kind).is_some() {
                self.take_away(kind);
            }
        }
        if self.host.is_some() {
            for kind in [ClipKind::Clipboard, ClipKind::Primary] {
                self.offer_to_host(kind);
            }
        }
    }

    /// An app holds something new.
    fn offered(&mut self, kind: ClipKind, source: Source, names: Vec<String>) {
        self.clips.next_offer = self.clips.next_offer.wrapping_add(1).max(1);
        let id = self.clips.next_offer;
        let reads_files = names.iter().any(|name| name == FILES);
        self.clips.host.remove(&kind);
        self.clips.offered.insert(
            kind,
            Offered {
                id,
                source: source.clone(),
                names,
                files: Vec::new(),
            },
        );
        if !reads_files {
            self.offer_to_host(kind);
            return;
        }
        // The host is told which files they are, so the list is read first.
        let started = pipe().and_then(|(read, write)| {
            self.send_from(&source, FILES.to_owned(), write);
            let mut list = Vec::new();
            self.handle
                .insert_source(
                    Generic::new(read, Interest::READ, Mode::Level),
                    move |_, pipe, state| {
                        let mut piece = [0u8; 4096];
                        // SAFETY: the pipe is only read, and stays the source's.
                        match unsafe { pipe.get_mut() }.read(&mut piece) {
                            Ok(length) if length > 0 && list.len() < 1 << 20 => {
                                list.extend_from_slice(&piece[..length]);
                                Ok(PostAction::Continue)
                            }
                            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                                Ok(PostAction::Continue)
                            }
                            _ => {
                                if let Some(offered) = state
                                    .clips
                                    .offered
                                    .get_mut(&kind)
                                    .filter(|offered| offered.id == id)
                                {
                                    offered.files = local_files(&String::from_utf8_lossy(&list))
                                        .into_iter()
                                        .map(PathBuf::from)
                                        .collect();
                                    state.offer_to_host(kind);
                                }
                                Ok(PostAction::Remove)
                            }
                        }
                    },
                )
                .map(drop)
                .map_err(|error| io::Error::other(error.to_string()))
        });
        if let Err(error) = started {
            eprintln!("dsl-compositor: copied files are not read: {error}");
            self.offer_to_host(kind);
        }
    }

    fn offer_to_host(&mut self, kind: ClipKind) {
        let Some(offered) = self.clips.offered.get(&kind) else {
            return;
        };
        let files = offered
            .files
            .iter()
            .map(|path| {
                let about = std::fs::metadata(path).ok();
                ClipFile {
                    name: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    size: about.as_ref().map_or(0, std::fs::Metadata::len),
                    size_known: about.is_some_and(|about| about.is_file()),
                    // The host reaches the guest's files by the same path in its share.
                    path: path.to_string_lossy().into_owned(),
                }
            })
            .collect();
        let offer = ClipOffer {
            kind: kind as i32,
            offer_id: offered.id,
            mime_types: for_host(&offered.names),
            files,
            icon: self
                .clips
                .icon
                .as_ref()
                .filter(|_| kind == ClipKind::Drag)
                .and_then(|icon| super::input::drawn(icon, self.main_scale())),
        };
        self.tell(Body::ClipOffer(offer));
    }

    fn withdrawn(&mut self, kind: ClipKind) {
        if self.clips.offered.remove(&kind).is_some() {
            self.clips.next_offer = self.clips.next_offer.wrapping_add(1).max(1);
            self.tell(Body::ClipOffer(ClipOffer {
                kind: kind as i32,
                offer_id: self.clips.next_offer,
                ..Default::default()
            }));
        }
    }

    /// Has the app that holds `source` write it into `pipe`.
    fn send_from(&mut self, source: &Source, name: String, pipe: OwnedFd) {
        let done = match source {
            Source::Wayland(SelectionTarget::Clipboard) => {
                request_data_device_client_selection(&self.seat, name, pipe)
                    .map_err(|error| error.to_string())
            }
            Source::Wayland(SelectionTarget::Primary) => {
                request_primary_client_selection(&self.seat, name, pipe)
                    .map_err(|error| error.to_string())
            }
            Source::X11(target) => match self.x11.wm.as_mut() {
                Some(wm) => wm
                    .send_selection(*target, name, pipe, self.handle.clone())
                    .map_err(|error| error.to_string()),
                None => Err("the X server is gone".to_owned()),
            },
            Source::Drag(source) => {
                source.send(name, pipe.as_fd());
                Ok(())
            }
        };
        if let Err(error) = done {
            eprintln!("dsl-compositor: a copied content is not read: {error}");
        }
    }

    /// The host pastes, or takes the next piece of what it pastes.
    pub fn host_reads(&mut self, read: ClipRead) {
        let request = read.request_id;
        let refuse = |state: &mut State, why: String| {
            state.tell(Body::ClipData(ClipData {
                request_id: request,
                end: true,
                error: why,
                ..Default::default()
            }));
        };
        let kind = ClipKind::try_from(read.kind).unwrap_or_default();
        if read.length == 0 {
            // Nobody reads the rest.
            if let Some(token) = (self.clips.reading.remove(&request)).and_then(|one| one.waiting) {
                self.handle.remove(token);
            }
            return;
        }
        let length = read.length.min(CLIP_PIECE) as usize;
        if read.offset > 0 && self.clips.reading.contains_key(&request) {
            self.read_more(request, length);
            return;
        }
        let Some(offered) = self
            .clips
            .offered
            .get(&kind)
            .filter(|offered| offered.id == read.offer_id)
        else {
            return refuse(self, "something else was copied since".to_owned());
        };
        match read.what {
            Some(What::File(index)) => {
                let Some(path) = offered.files.get(index as usize) else {
                    return refuse(self, "no such file".to_owned());
                };
                let mut data = vec![0u8; length];
                match File::open(path).and_then(|file| file.read_at(&mut data, read.offset)) {
                    Ok(read) => {
                        data.truncate(read);
                        self.tell(Body::ClipData(ClipData {
                            request_id: request,
                            end: read == 0,
                            data: data.into(),
                            error: String::new(),
                        }));
                    }
                    Err(error) => refuse(self, error.to_string()),
                }
            }
            Some(What::MimeType(wanted)) => {
                let Some(name) = source_name(&offered.names, &wanted).map(str::to_owned) else {
                    return refuse(self, "the app has no such format".to_owned());
                };
                let source = offered.source.clone();
                match pipe() {
                    Ok((read, write)) => {
                        self.send_from(&source, name, write);
                        self.clips.reading.insert(
                            request,
                            Reading {
                                pipe: read,
                                wanted: 0,
                                waiting: None,
                            },
                        );
                        self.read_more(request, length);
                    }
                    Err(error) => refuse(self, error.to_string()),
                }
            }
            None => refuse(self, "nothing was asked for".to_owned()),
        }
    }

    /// Sends the host the next piece, now or once the app wrote one.
    fn read_more(&mut self, request: u32, wanted: usize) {
        let Some(reading) = self.clips.reading.get_mut(&request) else {
            return;
        };
        reading.wanted = wanted.max(1);
        let mut data = vec![0u8; reading.wanted];
        match reading.pipe.read(&mut data) {
            Ok(length) => {
                data.truncate(length);
                if length == 0 {
                    self.clips.reading.remove(&request);
                }
                self.tell(Body::ClipData(ClipData {
                    request_id: request,
                    end: length == 0,
                    data: data.into(),
                    error: String::new(),
                }));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let waits = reading.pipe.try_clone().map(|pipe| {
                    self.handle.insert_source(
                        Generic::new(pipe, Interest::READ, Mode::OneShot),
                        move |_, _, state| {
                            if let Some(reading) = state.clips.reading.get_mut(&request) {
                                reading.waiting = None;
                                let wanted = reading.wanted;
                                state.read_more(request, wanted);
                            }
                            Ok(PostAction::Remove)
                        },
                    )
                });
                if let (Ok(Ok(token)), Some(reading)) =
                    (waits, self.clips.reading.get_mut(&request))
                {
                    reading.waiting = Some(token);
                }
            }
            Err(error) => {
                self.clips.reading.remove(&request);
                self.tell(Body::ClipData(ClipData {
                    request_id: request,
                    end: true,
                    error: error.to_string(),
                    ..Default::default()
                }));
            }
        }
    }

    /// The host's user copied something, or dragged it to the apps.
    pub fn host_offers(&mut self, offer: ClipOffer) {
        let Ok(kind) = ClipKind::try_from(offer.kind) else {
            return;
        };
        if kind == ClipKind::Drag {
            self.clips.host.insert(kind, offer);
            return;
        }
        // Files fetched for the offer before are of no more use, but to an app that has them
        // open, which keeps them.
        if self.clips.fetching.is_empty() && kind == ClipKind::Clipboard {
            let _ = std::fs::remove_dir_all(fetched());
        }
        self.clips.offered.remove(&kind);
        if offer.mime_types.is_empty() {
            self.clips.host.remove(&kind);
            self.take_away(kind);
            return;
        }
        let names = for_apps(&offer.mime_types);
        self.clips.host.insert(kind, offer);
        let target = match kind {
            ClipKind::Primary => SelectionTarget::Primary,
            _ => SelectionTarget::Clipboard,
        };
        self.x11_selection(target, Some(names.clone()));
        let (display, seat) = (self.display.clone(), self.seat.clone());
        match target {
            SelectionTarget::Clipboard => {
                set_data_device_selection::<State>(&display, &seat, names, Holder::Host)
            }
            SelectionTarget::Primary => {
                set_primary_selection::<State>(&display, &seat, names, Holder::Host)
            }
        }
    }

    fn take_away(&mut self, kind: ClipKind) {
        let (display, seat) = (self.display.clone(), self.seat.clone());
        if kind == ClipKind::Primary {
            clear_primary_selection::<State>(&display, &seat);
            self.x11_selection(SelectionTarget::Primary, None);
        } else {
            clear_data_device_selection::<State>(&display, &seat);
            self.x11_selection(SelectionTarget::Clipboard, None);
        }
    }

    fn x11_selection(&mut self, target: SelectionTarget, names: Option<Vec<String>>) {
        if let Some(wm) = self.x11.wm.as_mut() {
            if let Err(error) = wm.new_selection(target, names) {
                eprintln!("dsl-compositor: X11 apps are not offered what was copied: {error}");
            }
        }
    }

    /// What there is to paste, for an X server that just started.
    pub fn clips_for_x11(&mut self) {
        for (kind, target) in [
            (ClipKind::Clipboard, SelectionTarget::Clipboard),
            (ClipKind::Primary, SelectionTarget::Primary),
        ] {
            let names = match (self.clips.host.get(&kind), self.clips.offered.get(&kind)) {
                (Some(offer), _) => for_apps(&offer.mime_types),
                (None, Some(offered)) => offered.names.clone(),
                (None, None) => continue,
            };
            self.x11_selection(target, Some(names));
        }
    }

    /// An app pastes what the host has.
    fn paste(&mut self, kind: ClipKind, wanted: String, pipe: OwnedFd) {
        let Some(offer) = self.clips.host.get(&kind) else {
            return;
        };
        let pipe = match wait_never(&pipe) {
            Ok(()) => File::from(pipe),
            Err(error) => {
                eprintln!("dsl-compositor: nothing is pasted: {error}");
                return;
            }
        };
        let Some(mime) = source_name(&offer.mime_types, &wanted).map(str::to_owned) else {
            return;
        };
        let offer_id = offer.offer_id;
        self.clips.next_read = self.clips.next_read.wrapping_add(1).max(1);
        let request = self.clips.next_read;
        if mime == FILES && !offer.files.is_empty() {
            let folder = fetched().join(offer_id.to_string());
            let left = offer
                .files
                .iter()
                .enumerate()
                .filter(|(_, file)| file.path.is_empty())
                .map(|(index, file)| (index as u32, folder.join(safe_name(&file.name))))
                .collect();
            self.clips.fetching.insert(
                request,
                Fetching {
                    pipe,
                    kind,
                    offer: offer_id,
                    left,
                    now: None,
                    offset: 0,
                },
            );
            self.fetch(request);
            return;
        }
        self.clips.writing.insert(
            request,
            Writing {
                pipe,
                left: Vec::new(),
                offset: 0,
                ended: false,
                kind,
                offer: offer_id,
                mime,
            },
        );
        self.write_more(request);
    }

    /// Writes what came to the app, and asks the host for more once the app took it.
    fn write_more(&mut self, request: u32) {
        let Some(writing) = self.clips.writing.get_mut(&request) else {
            return;
        };
        while !writing.left.is_empty() {
            match writing.pipe.write(&writing.left) {
                Ok(length) => {
                    writing.left.drain(..length);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    let waits = writing.pipe.try_clone().map(|pipe| {
                        self.handle.insert_source(
                            Generic::new(pipe, Interest::WRITE, Mode::OneShot),
                            move |_, _, state| {
                                state.write_more(request);
                                Ok(PostAction::Remove)
                            },
                        )
                    });
                    if !matches!(waits, Ok(Ok(_))) {
                        self.clips.writing.remove(&request);
                    }
                    return;
                }
                Err(_) => {
                    // The app stopped reading.
                    if let Some(writing) = self.clips.writing.remove(&request) {
                        self.tell(Body::ClipRead(ClipRead {
                            request_id: request,
                            kind: writing.kind as i32,
                            offer_id: writing.offer,
                            what: Some(What::MimeType(writing.mime)),
                            offset: writing.offset,
                            length: 0,
                        }));
                    }
                    return;
                }
            }
        }
        if writing.ended {
            self.clips.writing.remove(&request);
            return;
        }
        let read = ClipRead {
            request_id: request,
            kind: writing.kind as i32,
            offer_id: writing.offer,
            what: Some(What::MimeType(writing.mime.clone())),
            offset: writing.offset,
            length: CLIP_PIECE,
        };
        self.tell(Body::ClipRead(read));
    }

    /// Asks for the next piece of the files, or gives the app the addresses once they are here.
    fn fetch(&mut self, request: u32) {
        let Some(fetching) = self.clips.fetching.get_mut(&request) else {
            return;
        };
        if let Some((index, path)) = fetching.left.front() {
            if fetching.now.is_none() {
                let made = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| File::create(path));
                match made {
                    Ok(file) => fetching.now = Some(file),
                    Err(error) => {
                        eprintln!("dsl-compositor: a file is not pasted: {error}");
                        self.clips.fetching.remove(&request);
                        return;
                    }
                }
            }
            let read = ClipRead {
                request_id: request,
                kind: fetching.kind as i32,
                offer_id: fetching.offer,
                what: Some(What::File(*index)),
                offset: fetching.offset,
                length: CLIP_PIECE,
            };
            self.tell(Body::ClipRead(read));
            return;
        }
        let Some(fetching) = self.clips.fetching.remove(&request) else {
            return;
        };
        let folder = fetched().join(fetching.offer.to_string());
        let list: String = self
            .clips
            .host
            .get(&fetching.kind)
            .map(|offer| {
                offer
                    .files
                    .iter()
                    .map(|file| {
                        let path = if file.path.is_empty() {
                            folder
                                .join(safe_name(&file.name))
                                .to_string_lossy()
                                .into_owned()
                        } else {
                            file.path.clone()
                        };
                        format!("{}\r\n", address(&path))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.clips.writing.insert(
            request,
            Writing {
                pipe: fetching.pipe,
                left: list.into_bytes(),
                offset: 0,
                ended: true,
                kind: fetching.kind,
                offer: fetching.offer,
                mime: FILES.to_owned(),
            },
        );
        self.write_more(request);
    }

    /// A piece the host was asked for.
    pub fn host_data(&mut self, data: ClipData) {
        let request = data.request_id;
        if !data.error.is_empty() {
            eprintln!(
                "dsl-compositor: the host gives nothing to paste: {}",
                data.error
            );
        }
        if let Some(writing) = self.clips.writing.get_mut(&request) {
            writing.offset += data.data.len() as u64;
            writing.left = data.data.to_vec();
            writing.ended = data.end || !data.error.is_empty() || writing.left.is_empty();
            self.write_more(request);
        } else if let Some(fetching) = self.clips.fetching.get_mut(&request) {
            let written = match &mut fetching.now {
                Some(file) => file.write_all(&data.data),
                None => Ok(()),
            };
            fetching.offset += data.data.len() as u64;
            if let Err(error) = &written {
                eprintln!("dsl-compositor: a file is not pasted: {error}");
            }
            if written.is_err() || !data.error.is_empty() {
                // An app is given no file that is not whole.
                self.clips.fetching.remove(&request);
                return;
            }
            if data.end || data.data.is_empty() {
                fetching.now = None;
                fetching.offset = 0;
                fetching.left.pop_front();
            }
            self.fetch(request);
        }
    }

    /// The host's user drags over the apps' windows.
    pub fn host_drags(&mut self, step: DragStep) {
        let own = self
            .clips
            .offered
            .get(&ClipKind::Drag)
            .is_some_and(|offered| offered.id == step.offer_id)
            && self.clips.host_drag.is_none()
            && !self.clips.host.contains_key(&ClipKind::Drag);
        let Some(what) = step.step else { return };
        match what {
            Step::Over(over) => {
                let Some((focus, location)) = self.under_drag(&over) else {
                    return;
                };
                let serial = SERIAL_COUNTER.next_serial();
                let pointer = self.pointer.clone();
                if !own && self.clips.host_drag != Some(step.offer_id) {
                    let Some(offer) = self.clips.host.get(&ClipKind::Drag) else {
                        return;
                    };
                    let metadata = SourceMetadata {
                        mime_types: for_apps(&offer.mime_types),
                        dnd_action: wayland_actions(over.actions),
                    };
                    self.clips.host_drag = Some(step.offer_id);
                    self.clips.accepts = DragAction::Unspecified;
                    let (display, seat) = (self.display.clone(), self.seat.clone());
                    start_dnd::<State>(
                        &display,
                        &seat,
                        self,
                        serial,
                        Some(GrabStartData {
                            focus: None,
                            button: 0x110,
                            location,
                        }),
                        None,
                        metadata,
                    );
                }
                pointer.motion(
                    self,
                    focus,
                    &MotionEvent {
                        location,
                        serial,
                        time: now(),
                    },
                );
                pointer.frame(self);
            }
            Step::Left(_) => {
                self.drag_nowhere();
                if self.clips.host_drag.is_some() {
                    self.end_host_drag();
                }
            }
            Step::Dropped(_) => {
                // Letting go of the button is the drop, for the grab of either side.
                self.let_go();
            }
            Step::Finished(action) => {
                // The drag this side's app began ended at the host.
                let action = DragAction::try_from(action).unwrap_or_default();
                let done = matches!(action, DragAction::Copy | DragAction::Move);
                if let (
                    true,
                    Some(Offered {
                        source: Source::Drag(source),
                        ..
                    }),
                ) = (done, self.clips.offered.get(&ClipKind::Drag))
                {
                    if source.version() >= 3 {
                        source.action(match action {
                            DragAction::Move => DndAction::Move,
                            _ => DndAction::Copy,
                        });
                        source.dnd_drop_performed();
                        source.dnd_finished();
                    }
                }
                self.drag_nowhere();
                self.let_go();
                self.clips.offered.remove(&ClipKind::Drag);
            }
            Step::Accepts(_) => {}
        }
    }

    fn under_drag(
        &self,
        over: &dsl_windows_protocol::types::DragOver,
    ) -> Option<super::input::Under> {
        self.windows.get(&over.window_id)?;
        Some(self.under(over.window_id, f64::from(over.x), f64::from(over.y)))
    }

    fn drag_nowhere(&mut self) {
        let pointer = self.pointer.clone();
        let location = pointer.current_location();
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: now(),
            },
        );
        pointer.frame(self);
    }

    fn end_host_drag(&mut self) {
        self.drag_nowhere();
        self.let_go();
        self.clips.host_drag = None;
        self.clips.host.remove(&ClipKind::Drag);
    }

    fn tell_accepts(&mut self, action: DragAction) {
        let Some(offer_id) = self.clips.host_drag else {
            return;
        };
        if std::mem::replace(&mut self.clips.accepts, action) != action {
            self.tell(Body::DragStep(DragStep {
                offer_id,
                step: Some(Step::Accepts(action as i32)),
            }));
        }
    }

    fn finish_host_drag(&mut self, action: DragAction) {
        if let Some(offer_id) = self.clips.host_drag.take() {
            self.tell(Body::DragStep(DragStep {
                offer_id,
                step: Some(Step::Finished(action as i32)),
            }));
        }
    }

    /// An X11 app copied something.
    pub fn x11_copied(&mut self, target: SelectionTarget, names: Vec<String>) {
        let kind = kind_of(target);
        let (display, seat) = (self.display.clone(), self.seat.clone());
        match target {
            SelectionTarget::Clipboard => {
                set_data_device_selection::<State>(&display, &seat, names.clone(), Holder::X11)
            }
            SelectionTarget::Primary => {
                set_primary_selection::<State>(&display, &seat, names.clone(), Holder::X11)
            }
        }
        self.offered(kind, Source::X11(target), names);
    }

    pub fn x11_cleared(&mut self, target: SelectionTarget) {
        let kind = kind_of(target);
        let x11 = matches!(
            self.clips.offered.get(&kind),
            Some(Offered {
                source: Source::X11(_),
                ..
            })
        );
        if x11 {
            self.withdrawn(kind);
            self.take_away(kind);
        }
    }

    /// An X11 app pastes.
    pub fn x11_pastes(&mut self, target: SelectionTarget, name: String, pipe: OwnedFd) {
        let kind = kind_of(target);
        if self.clips.host.contains_key(&kind) {
            self.paste(kind, name, pipe);
            return;
        }
        let source = self.clips.offered.get(&kind).and_then(|offered| {
            Some((
                offered.source.clone(),
                source_name(&offered.names, &name)?.to_owned(),
            ))
        });
        if let Some((source @ Source::Wayland(_), name)) = source {
            self.send_from(&source, name, pipe);
        }
    }
}

/// A file's name without anything that leads elsewhere.
fn safe_name(name: &str) -> String {
    Path::new(&name.replace('\\', "/")).file_name().map_or_else(
        || "file".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl SelectionHandler for State {
    type SelectionUserData = Holder;

    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<State>,
    ) {
        let kind = kind_of(target);
        match source {
            Some(source) => {
                let names = source.mime_types();
                self.x11_selection(target, Some(names.clone()));
                // The selection is the app's once this returns, and can be read only then.
                self.handle.insert_idle(move |state| {
                    state.offered(kind, Source::Wayland(target), names);
                });
            }
            None => {
                self.x11_selection(target, None);
                self.withdrawn(kind);
            }
        }
    }

    fn send_selection(
        &mut self,
        target: SelectionTarget,
        name: String,
        pipe: OwnedFd,
        _: Seat<State>,
        holder: &Holder,
    ) {
        match holder {
            Holder::Host => self.paste(kind_of(target), name, pipe),
            Holder::X11 => {
                let names = self
                    .clips
                    .offered
                    .get(&kind_of(target))
                    .map(|offered| offered.names.clone())
                    .unwrap_or_default();
                let name = source_name(&names, &name).map_or(name.clone(), str::to_owned);
                self.send_from(&Source::X11(target), name, pipe);
            }
        }
    }
}

impl ClientDndGrabHandler for State {
    fn started(&mut self, source: Option<WlDataSource>, icon: Option<WlSurface>, _: Seat<State>) {
        // Without a source the drag is the app's own affair and stays in its windows.
        let Some(source) = source else { return };
        let names = with_source_metadata(&source, |about| about.mime_types.clone());
        if let Ok(names) = names {
            self.clips.host.remove(&ClipKind::Drag);
            // The app draws the icon with what it sends next.
            self.handle.insert_idle(move |state| {
                state.clips.icon = icon;
                state.offered(ClipKind::Drag, Source::Drag(source), names);
            });
        }
    }

    fn dropped(&mut self, _: Option<WlSurface>, _validated: bool, _: Seat<State>) {
        self.clips.icon = None;
        self.withdrawn(ClipKind::Drag);
    }
}

impl ServerDndGrabHandler for State {
    fn accept(&mut self, name: Option<String>, _: Seat<State>) {
        if name.is_none() {
            self.tell_accepts(DragAction::None);
        }
    }

    fn action(&mut self, action: DndAction, _: Seat<State>) {
        self.tell_accepts(drag_action(action));
    }

    fn cancelled(&mut self, _: Seat<State>) {
        self.finish_host_drag(DragAction::None);
    }

    fn send(&mut self, name: String, pipe: OwnedFd, _: Seat<State>) {
        self.paste(ClipKind::Drag, name, pipe);
    }

    fn finished(&mut self, _: Seat<State>) {
        let action = match self.clips.accepts {
            DragAction::Unspecified => DragAction::Copy,
            action => action,
        };
        self.finish_host_drag(action);
    }
}

impl DataDeviceHandler for State {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device
    }
}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr5_a_pasted_files_name_leads_nowhere_else() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("a\\b.txt"), "b.txt");
        assert_eq!(safe_name(".."), "file");
    }

    #[test]
    fn lfr5_a_drags_actions_go_both_ways() {
        let both = 1 << DragAction::Copy as u32 | 1 << DragAction::Move as u32;
        assert_eq!(wayland_actions(both), DndAction::Copy | DndAction::Move);
        assert_eq!(drag_action(DndAction::Move), DragAction::Move);
        assert_eq!(drag_action(DndAction::empty()), DragAction::None);
    }
}
