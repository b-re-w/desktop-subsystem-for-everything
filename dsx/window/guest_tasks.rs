//! The guests' windows as the shared window code knows them, and what it does to them as the
//! guests hear it.
//!
//! The window code numbers the windows of every program it shows, a guest those of its own apps.
//! [`Tasks`] keeps which is which. A window whose app draws no title bar has the host's above what
//! the app draws: there a window is higher than the guest knows by that band, and everything the
//! guest sees or says is measured from below it.
//!
//! What a guest says is checked here; a window code's number never comes from one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::marker::PhantomData;
use std::time::{Duration, Instant};

use crate::compositor::popup_place::{PopupPlace, PopupSide};
use crate::compositor::window_hosts::HostedApp;
use crate::compositor::window_monitor::MonitorScreen;
use crate::guest_model::GuestModel;
use crate::ime::{EditorText, ImeCursor, ImeEditor, ImeEvent};
use crate::input::seat_keys::{SeatInput, SeatLayout};
use crate::input::{CaptureInput, InputEvent};
use crate::tasks::{
    AppLook, Bounds, DensityCaption, FullScreenRequest, OverlayWindow, PinShortcutRequest, Task,
    TaskEvent, TaskRequest, OVERLAY_ID_BASE,
};
use crate::window_words::{
    OwnFrame, PointerImage, PointerLook, PointerShape, WindowCall, WindowEdges, WindowPlace,
    WindowWord,
};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{
    window_call::Call, AppDescribed, CursorImage, CursorShape, Edge, KeyPressed, KeyboardLayout,
    LayoutKey, Monitor, Monitors, Popup, WindowCall as Asked, WindowConfigure, WindowCursor,
    WindowUpdated,
};
use dsx_protocol::control;

/// What an app of a desktop draws a window at a scale of 100% with, in dots per inch.
pub const BASE: u32 = 96;

/// The most pixels a window has on a side: no GPU has a larger texture.
const MOST_PIXELS: u32 = 16_384;

/// How many windows a renderer has numbers for (`DSX_MAX_TASK_DISPLAYS`, `dsx_display_id.h`).
const RENDERER_DISPLAYS: u32 = 63;

/// The most windows a guest may have open. A window manager of a PC sees dozens.
const MOST_WINDOWS: usize = 4_096;

/// What tells the guests of one subsystem from another's here. Each guest goes by a name of its subsystem's.
pub trait Guests: fmt::Debug + Clone + Default + PartialEq + Eq + Send + 'static {
    fn model() -> &'static GuestModel;

    /// The host's name for the app that the guest calls `app`, one that
    /// [`AppModel::is_package`](crate::guest_model::AppModel::is_package) takes.
    fn package(guest: &str, app: &str) -> String;

    /// What people call the app that the guest calls `app`, until the guest says it.
    fn called(app: &str) -> String;

    /// An app's name or a window's title as the desktop shows it, which says of a sandbox's that it
    /// is one.
    fn shown(name: &str) -> String;

    /// Whether an app draws at the scale of the monitor that its window is on, whichever that is. The windows of a guest
    /// that draws at one scale alone are shown larger or smaller on a monitor of another.
    fn follows_scale() -> bool;

    /// The kernel that the guest is on. Those on one have one renderer.
    fn kernel_of(guest: &str) -> &str;
}

/// What the host knows of an app of a guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App<K> {
    /// As [`Guests::package`] gives it.
    pub id: String,
    pub name: String,
    pub icon_png: Vec<u8>,
    caption_icon_png: Vec<u8>,
    of: PhantomData<K>,
}

impl<K: Guests> AppLook for App<K> {
    fn package_name(&self) -> &str {
        &self.id
    }
    fn display_name(&self) -> &str {
        &self.name
    }
    fn icon_png(&self) -> &[u8] {
        &self.icon_png
    }
    fn caption_icon_png(&self) -> &[u8] {
        &self.caption_icon_png
    }
    fn multiple_windows(&self) -> bool {
        // An app opens its windows itself.
        false
    }
}

impl<K: Guests> HostedApp for App<K> {
    fn guest() -> &'static GuestModel {
        K::model()
    }
    fn set_caption_icon_png(&mut self, png: Vec<u8>) {
        self.caption_icon_png = png;
    }
}

/// What the window code is told of a window. No app here asks for a shortcut on the desktop: its
/// entry in the start menu is one.
pub type Change<K> = TaskEvent<App<K>, PinShortcutRequest>;

/// What has to be done after a guest or the window code said something, in this order.
#[derive(Debug, PartialEq)]
pub enum Do<K> {
    /// For the window code.
    Change(Change<K>),
    Word(i32, WindowWord),
    /// Where the desktop puts the popup of this number, where the desktop places popups
    /// ([`Monitors::host_places_popups`]).
    Place(i32, PopupPlace),
    /// For a guest, by its number.
    Tell(u32, Body),
    /// The window of this display takes frames, or is no more.
    Opened(u32),
    Ended(u32),
}

struct Window {
    guest: u32,
    /// The guest's own number of it.
    id: i32,
    package: String,
    popup: bool,
    told: WindowUpdated,
    /// The window it is a dialog of, as the window code last heard.
    owner: Option<i32>,
    own_frame: Option<OwnFrame>,
    /// How high the host's title bar is over the app's content, in the app's pixels, and whether
    /// its window said so itself.
    band: u32,
    band_said: bool,
    /// What the guest is told of it.
    now: WindowConfigure,
    /// The guest was told, and the frames have a window.
    open: bool,
    /// The text of its editor, as the host's input method last heard of it or changed it.
    editor: Option<EditorText>,
}

impl Window {
    /// The app's content, in its pixels.
    fn content(&self) -> (u32, u32) {
        let bounds = (self.told.window.as_ref()).and_then(|window| window.bounds);
        let side = |from: i32, to: i32| (i64::from(to) - i64::from(from)).clamp(1, 16_384) as u32;
        bounds.map_or((1, 1), |b| (side(b.left, b.right), side(b.top, b.bottom)))
    }

    /// Whether the host draws its title bar.
    fn has_band(&self) -> bool {
        !self.popup && self.own_frame.is_none()
    }

    fn band(&self) -> u32 {
        if self.has_band() {
            self.band
        } else {
            0
        }
    }
}

/// A window as the renderer of its kernel knows it. A Linux host has none: it lets the apps have the
/// GPU itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RendererDisplay<'a> {
    pub kernel: &'a str,
    /// The renderer's own number for it.
    pub own: u32,
    /// The display its frames are known by here.
    pub display: u32,
    /// How high the host's title bar is over the app's content, in the app's pixels.
    pub band: u32,
}

/// The windows of every guest.
#[derive(Default)]
pub struct Tasks<K> {
    windows: BTreeMap<i32, Window>,
    /// The window code's number for each guest's window.
    numbers: HashMap<(u32, i32), i32>,
    /// The guests that are connected, by number.
    guests: BTreeMap<u32, String>,
    last_window: i32,
    last_popup: i32,
    /// The names and pictures the guests gave of their apps.
    apps: HashMap<String, App<K>>,
    active: Option<i32>,
    bands: Vec<DensityCaption>,
    layout: Option<SeatLayout>,
    monitors: Option<Monitors>,
    /// When the leading window's monitor drew last, and how often it does.
    refresh: Option<(Instant, Option<Duration>)>,
}

/// The guests' scale in 120ths at the window code's density.
pub fn scale_120_of(density: u32) -> u32 {
    (density.clamp(BASE / 4, BASE * 16) * 120 + BASE / 2) / BASE
}

fn edges_of(edge: i32) -> Option<WindowEdges> {
    let edges = |left, top, right, bottom| {
        Some(WindowEdges {
            left,
            top,
            right,
            bottom,
        })
    };
    match Edge::try_from(edge).ok()? {
        Edge::Unspecified => None,
        Edge::Top => edges(false, true, false, false),
        Edge::Bottom => edges(false, false, false, true),
        Edge::Left => edges(true, false, false, false),
        Edge::TopLeft => edges(true, true, false, false),
        Edge::BottomLeft => edges(true, false, false, true),
        Edge::Right => edges(false, false, true, false),
        Edge::TopRight => edges(false, true, true, false),
        Edge::BottomRight => edges(false, false, true, true),
    }
}

/// The monitors as the guests are told of them. `host_places_popups` where the desktop puts popups
/// beside their windows and tells no app where a window is.
pub fn told_monitors(screens: &[MonitorScreen], host_places_popups: bool) -> Monitors {
    let rect = |(left, top, right, bottom)| {
        Some(control::Rect {
            left,
            top,
            right,
            bottom,
        })
    };
    // Some desktops name no main monitor; the first is as good as any.
    let has_main = screens.iter().any(|screen| screen.monitor.main);
    let monitors = (screens.iter().enumerate()).map(|(at, screen)| Monitor {
        name: screen.monitor.id.clone(),
        area: rect(screen.area),
        work_area: rect(screen.monitor.work),
        scale_120: scale_120_of(screen.monitor.dpi),
        refresh_mhz: screen.refresh_mhz,
        main: screen.monitor.main || !has_main && at == 0,
    });
    Monitors {
        monitors: monitors.collect(),
        host_places_popups,
    }
}

/// How an app wants its popup placed.
fn place_of(popup: &Popup) -> PopupPlace {
    let Some(beside) = popup.beside else {
        return PopupPlace::at((popup.left, popup.top));
    };
    let side = |edge: i32| match Edge::try_from(edge).unwrap_or_default() {
        Edge::Unspecified => PopupSide::Middle,
        Edge::Top => PopupSide::Top,
        Edge::Bottom => PopupSide::Bottom,
        Edge::Left => PopupSide::Left,
        Edge::TopLeft => PopupSide::TopLeft,
        Edge::BottomLeft => PopupSide::BottomLeft,
        Edge::Right => PopupSide::Right,
        Edge::TopRight => PopupSide::TopRight,
        Edge::BottomRight => PopupSide::BottomRight,
    };
    let bounds = |rect: control::Rect| Bounds {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    PopupPlace {
        beside: bounds(beside),
        anchor: side(popup.anchor),
        gravity: side(popup.gravity),
        offset: (popup.offset_x, popup.offset_y),
        adjust: popup.adjust,
        body: popup.body.map(bounds),
    }
}

fn look_of(cursor: WindowCursor) -> Option<PointerLook> {
    Some(match CursorShape::try_from(cursor.shape).ok()? {
        CursorShape::Unspecified => PointerLook::default(),
        CursorShape::Hidden => PointerLook::Hidden,
        CursorShape::Image => PointerLook::Image(picture_of(cursor.image?)?.into()),
        shape => PointerLook::Shape(PointerShape::from_number(shape as u32)?),
    })
}

/// A picture of an app's, for the pointer or beside it.
pub fn picture_of(image: CursorImage) -> Option<PointerImage> {
    let hot = (image.hot_x, image.hot_y);
    PointerImage::new(image.width, image.height, hot, image.rgba.to_vec())
}

pub fn layout_body(layout: &SeatLayout) -> Body {
    Body::KeyboardLayout(KeyboardLayout {
        keys: (layout.keys.iter())
            .map(|key| LayoutKey {
                code: key.code,
                levels: key.levels.to_vec(),
                dead: key.dead,
                caps: key.caps,
            })
            .collect(),
        repeat_delay_ms: layout.repeat_delay_ms,
        repeat_rate: layout.repeat_rate,
        name: String::new(),
    })
}

fn vsync_body(since: Duration, period: Option<Duration>) -> Body {
    let nanos = |time: Duration| i64::try_from(time.as_nanos()).unwrap_or(i64::MAX);
    Body::DisplayVsync(control::DisplayVsync {
        since_vblank_ns: nanos(since),
        period_ns: period.map_or(0, nanos),
    })
}

impl<K: Guests> Tasks<K> {
    /// A guest connected, which goes by the name `name`.
    pub fn guest_up(&mut self, guest: u32, name: &str, now: Instant) -> Vec<Do<K>> {
        self.guests.insert(guest, name.to_owned());
        let monitors = self.monitors.clone().map(Body::Monitors);
        let layout = self.layout.as_ref().map(layout_body);
        let refresh = (self.refresh).map(|(at, period)| vsync_body(now - at, period));
        (monitors.into_iter().chain(layout).chain(refresh))
            .map(|body| Do::Tell(guest, body))
            .collect()
    }

    /// A guest ended, and with it its windows.
    pub fn guest_gone(&mut self, guest: u32) -> Vec<Do<K>> {
        self.guests.remove(&guest);
        let its: Vec<i32> = (self.windows.iter())
            .filter(|(_, window)| window.guest == guest)
            .map(|(number, _)| *number)
            .collect();
        its.into_iter()
            .flat_map(|number| self.end(number))
            .collect()
    }

    /// The lowest number that no window on the same kernel has at the renderer, which draws for all
    /// of them. 0 when every one is taken.
    fn free_renderer_display(&self, guest: u32) -> u32 {
        let kernel = |guest: u32| (self.guests.get(&guest)).map(|system| K::kernel_of(system));
        let taken: BTreeSet<u32> = (self.windows.values())
            .filter(|window| kernel(window.guest) == kernel(guest))
            .map(|window| window.now.renderer_display)
            .collect();
        (1..=RENDERER_DISPLAYS)
            .find(|free| !taken.contains(free))
            .unwrap_or(0)
    }

    /// The windows that have a number at the renderer of their kernel, with what their frames are
    /// known by here and how high the host's title bar is over them.
    pub fn renderer_displays(&self) -> impl Iterator<Item = RendererDisplay<'_>> {
        (self.windows.iter()).filter_map(|(number, window)| {
            let kernel = K::kernel_of(self.guests.get(&window.guest)?);
            let own = window.now.renderer_display;
            (own != 0).then_some(RendererDisplay {
                kernel,
                own,
                display: *number as u32,
                band: window.band(),
            })
        })
    }

    fn end(&mut self, number: i32) -> Vec<Do<K>> {
        let Some(window) = self.windows.remove(&number) else {
            return Vec::new();
        };
        self.numbers.remove(&(window.guest, window.id));
        if self.active == Some(number) {
            self.active = None;
        }
        vec![
            Do::Change(TaskEvent::Removed { task_id: number }),
            Do::Ended(number as u32),
        ]
    }

    /// The host's monitors are these now.
    pub fn monitors(&mut self, monitors: Monitors) -> Vec<Do<K>> {
        if self.monitors.as_ref() == Some(&monitors) {
            return Vec::new();
        }
        self.monitors = Some(monitors.clone());
        (self.guests.keys())
            .map(|guest| Do::Tell(*guest, Body::Monitors(monitors.clone())))
            .collect()
    }

    /// The guest whose window has the frames of `display`.
    pub fn whose(&self, display: u32) -> Option<u32> {
        let (guest, _, _) = self.place(i32::try_from(display).ok()?)?;
        Some(guest)
    }

    /// Whose the window `number` is, the guest's own number of it, and how high the host's title
    /// bar is over it in the pixels its app draws.
    pub fn place(&self, number: i32) -> Option<(u32, i32, u32)> {
        let window = self.windows.get(&number)?;
        Some((window.guest, window.id, window.band()))
    }

    fn number_of(&self, guest: u32, id: i32) -> Option<i32> {
        self.numbers.get(&(guest, id)).copied()
    }

    /// What a guest said of its windows. `None` for what is about something else.
    pub fn said(&mut self, guest: u32, body: Body) -> Option<Vec<Do<K>>> {
        let word = |number: Option<i32>, word| {
            let done = number.map(|number| Do::Word(number, word));
            done.into_iter().collect()
        };
        Some(match body {
            Body::WindowUpdated(told) => self.updated(guest, told),
            Body::WindowRemoved(gone) => match self.number_of(guest, gone.task_id) {
                Some(number) => self.end(number),
                None => Vec::new(),
            },
            Body::WindowCall(asked) => self.asked(guest, asked),
            Body::WindowCursor(cursor) => {
                let number = self.number_of(guest, cursor.window_id);
                match look_of(cursor) {
                    Some(look) => word(number, WindowWord::Pointer(look)),
                    None => Vec::new(),
                }
            }
            Body::AppDescribed(app) => self.described(guest, app),
            Body::ImeCursor(cursor) => {
                let number = self.number_of(guest, cursor.task_id);
                let window = number.and_then(|number| self.windows.get(&number));
                match (number, window, cursor.cursor) {
                    (Some(task_id), Some(window), Some(at)) => {
                        let down = |y: i32| y.saturating_add(window.band() as i32);
                        let cursor = ImeCursor {
                            left: at.left,
                            top: down(at.top),
                            right: at.right,
                            bottom: down(at.bottom),
                        };
                        vec![Do::Change(TaskEvent::ImeCursor { task_id, cursor })]
                    }
                    _ => Vec::new(),
                }
            }
            Body::ImeEditor(editor) => {
                let number = self.number_of(guest, editor.task_id);
                match (number, ImeEditor::from_control(&editor)) {
                    (Some(task_id), Ok((_, editor))) => {
                        if let Some(window) = self.windows.get_mut(&task_id) {
                            window.editor = Some(EditorText::of(&editor));
                        }
                        vec![Do::Change(TaskEvent::ImeEditor { task_id, editor })]
                    }
                    _ => Vec::new(),
                }
            }
            Body::PointerCapture(capture) => {
                let captured = capture.captured;
                (self.number_of(guest, capture.task_id).into_iter())
                    .map(|task_id| Do::Change(TaskEvent::PointerCapture { task_id, captured }))
                    .collect()
            }
            // The display is one that the host gave the window, so its frames are known by that already.
            Body::WindowFrames(_) => Vec::new(),
            _ => return None,
        })
    }

    fn package(&self, guest: u32, app: &str) -> String {
        let guest = self.guests.get(&guest).map_or("", String::as_str);
        let known = K::package(guest, app);
        if (K::model().apps.is_package)(&known) {
            known
        } else {
            // An app that says no name, or one of nothing but signs.
            K::package(guest, "app")
        }
    }

    fn described(&mut self, guest: u32, told: AppDescribed) -> Vec<Do<K>> {
        let id = self.package(guest, &told.app_id);
        // A picture may come without the name and a name without the picture: the other one stays.
        let known = self.apps.get(&id);
        let name = match known {
            _ if !told.name.trim().is_empty() => K::shown(&told.name),
            Some(known) => known.name.clone(),
            None => K::shown(&K::called(&told.app_id)),
        };
        let icon_png = match known {
            Some(known) if told.icon_png.is_empty() => known.icon_png.clone(),
            _ => told.icon_png.to_vec(),
        };
        let app = App {
            name,
            icon_png,
            caption_icon_png: Vec::new(),
            id: id.clone(),
            of: PhantomData,
        };
        if self.apps.get(&id) == Some(&app) {
            return Vec::new();
        }
        self.apps.insert(id, app.clone());
        vec![Do::Change(TaskEvent::App(app))]
    }

    /// Whether the desktop places the popups.
    fn places_popups(&self) -> bool {
        (self.monitors.as_ref()).is_some_and(|monitors| monitors.host_places_popups)
    }

    /// The number that the window code has for the window `id` of a guest.
    pub fn number(&self, guest: u32, id: i32) -> Option<i32> {
        self.number_of(guest, id)
    }

    /// The window that `told` belongs to, by the guest's number. An X11 menu may name none, and a
    /// desktop that places popups opens each from a window: then it is the one the user is in.
    fn parent_of(&self, guest: u32, told: &WindowUpdated) -> i32 {
        let said = told.parent_id;
        if told.popup.is_none() || !self.places_popups() || self.number_of(guest, said).is_some() {
            return said;
        }
        let id = told.window.as_ref().map(|window| window.task_id);
        let known = (id.and_then(|id| self.number_of(guest, id)))
            .and_then(|number| self.windows.get(&number))
            .filter(|window| window.popup)
            .map(|window| window.told.parent_id);
        let active = || {
            let window = self.windows.get(&self.active?)?;
            (window.guest == guest).then_some(window.id)
        };
        known.or_else(active).unwrap_or(said)
    }

    fn updated(&mut self, guest: u32, mut told: WindowUpdated) -> Vec<Do<K>> {
        told.parent_id = self.parent_of(guest, &told);
        let Some(about) = &told.window else {
            return Vec::new();
        };
        let Some(bounds) = about.bounds else {
            return Vec::new();
        };
        let sides = 1..=i64::from(MOST_PIXELS);
        if !sides.contains(&(i64::from(bounds.right) - i64::from(bounds.left)))
            || !sides.contains(&(i64::from(bounds.bottom) - i64::from(bounds.top)))
        {
            return Vec::new();
        }
        let id = about.task_id;
        let density = about.density_dpi.clamp(BASE / 4, BASE * 16);
        let popup = told.popup.is_some();
        let parent = (self.number_of(guest, told.parent_id))
            .and_then(|parent| self.windows.get(&parent))
            // A menu may be one of another menu; a dialog is a window's.
            .filter(|parent| parent.id != id && (popup || !parent.popup))
            .map(|parent| parent.package.clone());
        let known = self.number_of(guest, id).filter(|number| {
            (self.windows.get(number)).is_some_and(|window| {
                // A window does not turn into a menu: the app closed the one and opened the other.
                window.popup == popup
                    // One that became a dialog of another app's window opens again in that app's
                    // program: a window's dialogs are where the window is.
                    && (popup
                        || window.told.parent_id == told.parent_id
                        || (parent.as_ref()).is_none_or(|parent| *parent == window.package))
            })
        });
        let mut done = Vec::new();
        let number = match known {
            Some(number) => number,
            None => {
                if let Some(other) = self.number_of(guest, id) {
                    done.extend(self.end(other));
                }
                if self.windows.len() >= MOST_WINDOWS {
                    return done;
                }
                let number = if popup {
                    self.last_popup += 1;
                    OVERLAY_ID_BASE + self.last_popup
                } else {
                    self.last_window += 1;
                    self.last_window
                };
                // A menu or a dialog belongs to the program its window is in.
                let package = parent.unwrap_or_else(|| self.package(guest, &about.package_name));
                self.numbers.insert((guest, id), number);
                let band = self.band_at(density);
                let renderer_display = self.free_renderer_display(guest);
                self.windows.insert(
                    number,
                    Window {
                        guest,
                        id,
                        package,
                        popup,
                        told: told.clone(),
                        owner: None,
                        own_frame: None,
                        band: band.unwrap_or(0),
                        band_said: band.is_some(),
                        now: WindowConfigure {
                            window_id: id,
                            scale_120: scale_120_of(density),
                            display_id: number as u32,
                            renderer_display,
                            ..Default::default()
                        },
                        open: false,
                        editor: None,
                    },
                );
                number
            }
        };
        let first = known.is_none();
        let Some(window) = self.windows.get_mut(&number) else {
            return done;
        };
        let own_frame = told.app_draws_frame.then(|| OwnFrame {
            maximize: told.maximize_button.map(|at| Bounds {
                left: at.left,
                top: at.top,
                right: at.right,
                bottom: at.bottom,
            }),
        });
        window.told = told;
        if !popup && window.own_frame != own_frame {
            window.own_frame = own_frame;
            done.push(Do::Word(number, WindowWord::OwnFrame(own_frame)));
        }
        if popup && first {
            let parent = self.windows[&number].told.parent_id;
            if let Some(parent) = self.number_of(guest, parent) {
                done.push(Do::Word(number, WindowWord::PopupOf(parent)));
            }
        }
        let placed = (self.windows[&number].told.popup.as_ref()).filter(|_| self.places_popups());
        done.extend(placed.map(|popup| Do::Place(number, place_of(popup))));
        done.extend(self.owners());
        let task = self.task(number);
        if first && !self.apps.contains_key(&task.package_name) {
            // The window program shows the app's name before the guest says one.
            let window = &self.windows[&number];
            let app = (window.told.window.as_ref()).map_or("", |about| &about.package_name);
            let named = AppDescribed {
                app_id: app.to_owned(),
                name: if app.is_empty() {
                    task.label.clone()
                } else {
                    K::called(app)
                },
                ..Default::default()
            };
            done.extend(self.described(guest, named));
        }
        done.push(Do::Change(TaskEvent::Updated(task)));
        if first {
            done.push(Do::Change(TaskEvent::Frames {
                task_id: number,
                display_id: number as u32,
            }));
        }
        done
    }

    /// Which windows are dialogs of which others now, where that is news.
    fn owners(&mut self) -> Vec<Do<K>> {
        let news: Vec<_> = (self.windows.iter())
            .filter(|(_, window)| !window.popup)
            .filter_map(|(number, window)| {
                let owner = (self.number_of(window.guest, window.told.parent_id)).filter(|owner| {
                    let its = self.windows.get(owner);
                    owner != number
                        && its.is_some_and(|its| !its.popup && its.package == window.package)
                });
                (owner != window.owner).then_some((*number, owner))
            })
            .collect();
        (news.into_iter())
            .map(|(number, owner)| {
                if let Some(window) = self.windows.get_mut(&number) {
                    window.owner = owner;
                }
                Do::Word(number, WindowWord::OwnedBy(owner))
            })
            .collect()
    }

    /// The height of the title bar at `density`, as the window code last said it.
    fn band_at(&self, density: u32) -> Option<u32> {
        (self.bands.iter())
            .min_by_key(|band| band.density_dpi.abs_diff(density))
            .map(|band| {
                let height = u64::from(band.height) * u64::from(density);
                let at = u64::from(band.density_dpi.max(1));
                ((height + at / 2) / at).min(1_000) as u32
            })
    }

    /// The window as the window code has it, its title bar with it.
    fn task(&self, number: i32) -> Task {
        let window = &self.windows[&number];
        let band = window.band();
        let (width, height) = window.content();
        let height = height + band;
        let about = window.told.window.clone().unwrap_or_default();
        // What the app drew, not what it was asked for since.
        let density_dpi = about.density_dpi.clamp(BASE / 4, BASE * 16);
        let (left, top) = match &window.told.popup {
            Some(popup) => {
                let over = (self.number_of(window.guest, window.told.parent_id))
                    .and_then(|parent| self.windows.get(&parent))
                    .map_or(0, Window::band);
                (popup.left, popup.top.saturating_add(over as i32))
            }
            None => (0, 0),
        };
        let with_band = |side: u32| {
            if side == 0 {
                0
            } else {
                side.saturating_add(band)
            }
        };
        let bounds = Bounds {
            left,
            top,
            right: left.saturating_add(width as i32),
            bottom: top.saturating_add(height as i32),
        };
        if let Some(popup) = &window.told.popup {
            return Task {
                task_id: number,
                bounds,
                package_name: window.package.clone(),
                label: about.label,
                density_dpi,
                overlay: Some(OverlayWindow {
                    touchable: popup.touchable,
                    ..Default::default()
                }),
                ..Default::default()
            };
        }
        Task {
            task_id: number,
            bounds,
            package_name: window.package.clone(),
            label: K::shown(&about.label),
            focused: about.focused,
            density_dpi,
            max_width: about.max_width,
            max_height: with_band(about.max_height),
            min_width: about.min_width,
            min_height: with_band(about.min_height),
            fullscreen_request: if about.fullscreen {
                FullScreenRequest::Explicit
            } else {
                FullScreenRequest::None
            },
            // An app is told the scale of its window's monitor, and draws for it where it can.
            handles_density_change: K::follows_scale(),
            below_title_bar: band > 0,
            non_resizeable: about.non_resizeable,
            ..Default::default()
        }
    }

    fn asked(&mut self, guest: u32, asked: Asked) -> Vec<Do<K>> {
        let Some(number) = self.number_of(guest, asked.window_id) else {
            return Vec::new();
        };
        let Some(window) = self.windows.get_mut(&number) else {
            return Vec::new();
        };
        let call = match asked.call {
            Some(Call::Move(true)) => WindowCall::Move,
            Some(Call::Resize(edge)) => match edges_of(edge) {
                Some(edges) => WindowCall::Resize(edges),
                None => return Vec::new(),
            },
            Some(Call::Maximize(on)) => WindowCall::Maximize(on),
            Some(Call::Minimize(true)) => WindowCall::Minimize,
            Some(Call::Activate(true)) => WindowCall::Activate,
            // An app brought a window back that the user does not see. One that they see is back already.
            Some(Call::Minimize(false)) if window.now.suspended => WindowCall::Activate,
            Some(Call::Menu(at)) => WindowCall::Menu {
                x: at.x,
                y: at.y.saturating_add(window.band() as i32),
            },
            // How a window fills its monitor is what its task says.
            Some(Call::FullScreen(on)) => {
                if let Some(about) = window.told.window.as_mut() {
                    about.fullscreen = on;
                }
                return vec![Do::Change(TaskEvent::Updated(self.task(number)))];
            }
            Some(Call::Move(false) | Call::Minimize(false) | Call::Activate(false)) | None => {
                return Vec::new()
            }
        };
        vec![Do::Word(number, WindowWord::Call(call))]
    }

    /// The window code shows these windows now: the guests may draw for those that are new.
    pub fn listed(&mut self, shown: &[i32]) -> Vec<Do<K>> {
        let mut done = Vec::new();
        for number in shown {
            if let Some(window) = self.windows.get_mut(number).filter(|window| !window.open) {
                window.open = true;
                done.push(Do::Tell(window.guest, Body::WindowConfigure(window.now)));
                done.push(Do::Opened(*number as u32));
            }
        }
        done
    }

    /// What the window code asks of the guests, all that came at once: each window's app is told
    /// once what its window became.
    pub fn requests(&mut self, requests: Vec<TaskRequest>, now: Instant) -> Vec<Do<K>> {
        let mut done = Vec::new();
        let mut changed = BTreeSet::new();
        // The windows whose size came with this.
        let mut sized = BTreeSet::new();
        for request in requests {
            match request {
                TaskRequest::Close { task_id } => {
                    if let Some(window) = self.windows.get(&task_id) {
                        let close = control::CloseTask { task_id: window.id };
                        done.push(Do::Tell(window.guest, Body::CloseWindow(close)));
                    }
                }
                TaskRequest::Resize {
                    task_id,
                    width,
                    height,
                    ..
                } => {
                    if let Some(window) = self.windows.get_mut(&task_id) {
                        window.now.width = width.clamp(1, MOST_PIXELS);
                        window.now.height = height.saturating_sub(window.band()).max(1);
                        changed.insert(task_id);
                        sized.insert(task_id);
                    }
                }
                TaskRequest::SetDensity {
                    task_id,
                    density_dpi,
                    ..
                }
                | TaskRequest::SetOverlayDensity {
                    overlay_id: task_id,
                    density_dpi,
                } => {
                    let window = self.windows.get_mut(&task_id);
                    if let Some(window) = window.filter(|_| density_dpi != 0) {
                        window.now.scale_120 = scale_120_of(density_dpi);
                        changed.insert(task_id);
                    }
                }
                TaskRequest::SetCaption {
                    task_id, height, ..
                } => {
                    let Some(window) = self.windows.get_mut(&task_id) else {
                        continue;
                    };
                    let before = std::mem::replace(&mut window.band, height.min(1_000));
                    let said = std::mem::replace(&mut window.band_said, true);
                    if !window.has_band() || before == window.band {
                        continue;
                    }
                    if said {
                        // The window stays as high as it is, and its app gets the rest.
                        let was = window.content();
                        if !sized.contains(&task_id) {
                            window.now.width = was.0;
                            window.now.height = was.1;
                        }
                        let all = window.now.height + before;
                        window.now.height = all.saturating_sub(window.band).max(1);
                        changed.insert(task_id);
                        sized.insert(task_id);
                    } else {
                        // Nobody knew of the title bar: the window grows by it.
                        done.push(Do::Change(TaskEvent::Updated(self.task(task_id))));
                    }
                }
                TaskRequest::CaptionGeometry { bands } => self.bands = bands,
                TaskRequest::WindowPlaced { task_id, place } => {
                    if self.placed(task_id, place) {
                        sized.insert(task_id);
                    }
                    changed.insert(task_id);
                }
                TaskRequest::ActiveWindow { task_id } => {
                    let before = std::mem::replace(&mut self.active, task_id);
                    changed.extend(before.into_iter().chain(task_id));
                }
                TaskRequest::TasksShown { task_ids } => {
                    for (number, window) in &mut self.windows {
                        let suspended = !task_ids.contains(number);
                        // A menu is part of its window, which is told.
                        if !window.popup && window.open && window.now.suspended != suspended {
                            window.now.suspended = suspended;
                            changed.insert(*number);
                        }
                    }
                }
                TaskRequest::DisplayVsync {
                    since_vblank,
                    period,
                } => {
                    self.refresh = now.checked_sub(since_vblank).map(|at| (at, period));
                    done.extend(
                        (self.guests.keys())
                            .map(|guest| Do::Tell(*guest, vsync_body(since_vblank, period))),
                    );
                }
                TaskRequest::RequestFrame { task_id } => {
                    if let Some(window) = self.windows.get(&task_id) {
                        let again = control::RequestTaskFrame { task_id: window.id };
                        done.push(Do::Tell(window.guest, Body::RequestFrame(again)));
                    }
                }
                // What only a guest that shows its apps on a phone's screen does.
                TaskRequest::CaptionCompat { .. }
                | TaskRequest::Launch { .. }
                | TaskRequest::NewWindow { .. }
                | TaskRequest::OpenAppSettings { .. }
                | TaskRequest::SetFullScreen { .. }
                | TaskRequest::SetReturnSize { .. }
                | TaskRequest::SetTurnSize { .. }
                | TaskRequest::WindowsShown { .. }
                | TaskRequest::GraphicsWaits { .. }
                | TaskRequest::StopApp { .. }
                | TaskRequest::LaunchShortcut { .. }
                | TaskRequest::AnswerPinShortcut { .. }
                | TaskRequest::AnswerCapture(_)
                | TaskRequest::AnswerKeys { .. } => {}
            }
        }
        let active = self.active;
        for number in changed {
            let Some(window) = self.windows.get_mut(&number) else {
                continue;
            };
            window.now.activated = active == Some(number);
            window.now.keeps_size = !sized.contains(&number);
            if window.open {
                done.push(Do::Tell(window.guest, Body::WindowConfigure(window.now)));
            }
        }
        done
    }

    /// The desktop gave a window this place. True when its size goes with it.
    fn placed(&mut self, number: i32, place: WindowPlace) -> bool {
        let Some(window) = self.windows.get_mut(&number) else {
            return false;
        };
        let band = window.band();
        let now = &mut window.now;
        let shape = (now.maximized, now.full_screen, now.tiled);
        now.left = place.left;
        now.top = place.top.saturating_add(band as i32);
        now.maximized = place.maximized;
        now.full_screen = place.full_screen;
        now.tiled = place.snapped;
        now.resizing = place.resizing;
        if let Some(about) = window.told.window.as_mut() {
            // The user may have ended what the app asked for, or the other way round.
            about.fullscreen = place.full_screen;
        }
        let another = shape != (now.maximized, now.full_screen, now.tiled);
        if another && !K::follows_scale() {
            // The place is in the desktop's pixels, and the app's may be others. Its size comes by itself.
            return false;
        }
        if another && place.width > 0 && place.height > band {
            // An app that is told it is maximized before its size draws a frame of the old one.
            now.width = place.width.min(MOST_PIXELS);
            now.height = (place.height - band).min(MOST_PIXELS);
        }
        another
    }

    /// What the user did in a window, as its guest hears it.
    pub fn input(&mut self, event: InputEvent) -> Vec<Do<K>> {
        let number = event.task_id();
        if let InputEvent::Seat(SeatInput::Layout { layout, .. }) = event {
            if self.layout.as_ref() == Some(&layout) {
                return Vec::new();
            }
            let told = (self.guests.keys())
                .map(|guest| Do::Tell(*guest, layout_body(&layout)))
                .collect();
            self.layout = Some(layout);
            return told;
        }
        let Some(window) = self.windows.get_mut(&number) else {
            return Vec::new();
        };
        let (guest, id) = (window.guest, window.id);
        let bodies = match event {
            InputEvent::Pointer(pointer) => {
                let mut told = pointer.to_control();
                told.task_id = id;
                told.y -= window.band() as f32;
                vec![Body::Pointer(told)]
            }
            InputEvent::Capture(CaptureInput::Pointer(mut pointer)) => {
                pointer.task_id = id;
                match CaptureInput::Pointer(pointer).to_control() {
                    control::envelope::Body::CapturedPointer(told) => {
                        vec![Body::CapturedPointer(told)]
                    }
                    _ => Vec::new(),
                }
            }
            InputEvent::Capture(CaptureInput::Release { .. }) => {
                vec![Body::PointerCapture(control::PointerCapture {
                    task_id: id,
                    captured: false,
                })]
            }
            InputEvent::Seat(SeatInput::Key {
                code,
                down,
                caps_lock,
                num_lock,
                ..
            }) => vec![Body::Key(KeyPressed {
                window_id: id,
                code,
                down,
                caps_lock,
                num_lock,
            })],
            InputEvent::Ime(event) => typed(id, window.editor.as_mut(), event),
            // The key codes of a phone, which no window of these guests sends.
            InputEvent::Key(_) | InputEvent::Seat(SeatInput::Layout { .. }) => Vec::new(),
        };
        (bodies.into_iter())
            .map(|body| Do::Tell(guest, body))
            .collect()
    }
}

/// What the input method did in the editor of a guest's window `id`.
///
/// Linux's input methods compose new text, and delete beside the cursor; they do not take up text
/// that is there. So that a word can be converted again, it is deleted and composed anew, which
/// the app shows as one change.
fn typed(id: i32, editor: Option<&mut EditorText>, event: ImeEvent) -> Vec<Body> {
    let compose = |text: String| {
        Body::ImeComposition(control::ImeComposition {
            task_id: id,
            cursor: crate::ime::utf16_len(&text) as u32,
            text,
        })
    };
    let told = match (&event, editor.as_deref()) {
        (
            ImeEvent::Composition {
                text, cursor: at, ..
            },
            _,
        ) => vec![Body::ImeComposition(control::ImeComposition {
            task_id: id,
            text: text.clone(),
            cursor: *at,
        })],
        (ImeEvent::Commit { text, .. }, _) => vec![Body::ImeCommit(control::ImeCommit {
            task_id: id,
            text: text.clone(),
        })],
        (ImeEvent::DeleteSurrounding { before, after, .. }, _) => {
            vec![delete(id, *before, *after)]
        }
        (ImeEvent::SetComposingRegion { start, end, .. }, Some(text)) if start < end => {
            let part = (start.checked_sub(text.start)).zip(end.checked_sub(text.start));
            let word = part.and_then(|(from, to)| text.units.get(from as usize..to as usize));
            let (Some((start, end)), Some(word)) = (part, word) else {
                return Vec::new();
            };
            let word = String::from_utf16_lossy(word);
            let (from, to) = text.selection;
            if (from, to) == (start, end) {
                vec![compose(word)]
            } else if from == to && (start..=end).contains(&to) {
                vec![delete(id, to - start, end - to), compose(word)]
            } else {
                return Vec::new();
            }
        }
        // The composition ends, and its text stays.
        (ImeEvent::SetComposingRegion { .. }, Some(text)) => {
            let composed = (text.composition).and_then(|(from, to)| {
                (text.units.get(from as usize..to as usize)).map(String::from_utf16_lossy)
            });
            match composed {
                Some(text) => vec![Body::ImeCommit(control::ImeCommit { task_id: id, text })],
                None => return Vec::new(),
            }
        }
        (ImeEvent::SetComposingRegion { .. } | ImeEvent::SetSelection { .. }, _) => {
            return Vec::new()
        }
    };
    if let Some(editor) = editor {
        editor.apply(&event);
    }
    told
}

fn delete(id: i32, before: u32, after: u32) -> Body {
    Body::ImeDeleteSurrounding(control::ImeDeleteSurrounding {
        task_id: id,
        before_length: before,
        after_length: after,
    })
}
