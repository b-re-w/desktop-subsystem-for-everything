//! One window of a guest's app as a window of the desktop, and its frames.

use std::os::fd::{AsFd, OwnedFd};

use dsl_integration_protocol::desktop_id;
use dsl_windows_protocol::types::envelope::Body;
use dsl_windows_protocol::types::{
    window_call::Call, AppDescribed, BufferReleased, Edge, Popup, WindowConfigure, WindowFrame,
    WindowImage, WindowUpdated,
};
use dsx_base::sandbox::app_name;
use dsx_protocol::control;
use dsx_window::compositor::drawn_title_bar::CaptionIcon;
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_region::WlRegion,
    wl_surface::{self, WlSurface},
};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    presentation_time::client::wp_presentation_feedback::{self, WpPresentationFeedback},
    viewporter::client::wp_viewport::WpViewport,
};
use wayland_protocols::xdg::{
    activation::v1::client::xdg_activation_token_v1::{self, XdgActivationTokenV1},
    decoration::zv1::client::zxdg_toplevel_decoration_v1::{self, Mode, ZxdgToplevelDecorationV1},
    shell::client::{
        xdg_popup::{self, XdgPopup},
        xdg_positioner::{Anchor, ConstraintAdjustment, Gravity, XdgPositioner},
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, ResizeEdge, XdgToplevel},
    },
    toplevel_icon::v1::client::xdg_toplevel_icon_v1::XdgToplevelIconV1,
};

use super::super::buffers::{self, BufferEvent};
use super::title_bar::Band;
use super::State;
use crate::integration::is_sandbox;

/// What a surface of this process is, which every event on it is told by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    /// The content of this window.
    Window(u32),
    /// The title bar drawn over this window.
    Band(u32),
    /// A cursor, or the look of what is dragged.
    Picture,
}

/// What shape the desktop gave a window, in its own units; 0 for a side the app chooses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Shape {
    size: (i32, i32),
    pub maximized: bool,
    pub full_screen: bool,
    tiled: bool,
    pub activated: bool,
    resizing: bool,
    suspended: bool,
}

pub enum Role {
    Toplevel {
        toplevel: XdgToplevel,
        decoration: Option<ZxdgToplevelDecorationV1>,
        /// The desktop draws the title bar, as it last said.
        desktop_draws: bool,
    },
    Popup {
        popup: XdgPopup,
        parent: u32,
        /// Where the desktop put it from its parent, in the desktop's units.
        place: (i32, i32),
        /// What it was last placed by.
        by: Popup,
    },
}

pub struct Window {
    pub guest: u32,
    pub id: i32,
    pub surface: WlSurface,
    shell: XdgSurface,
    pub role: Role,
    viewport: WpViewport,
    fractional: Option<WpFractionalScaleV1>,
    /// The scale in 120ths.
    pub scale: u32,
    told: WindowUpdated,
    /// What the guest was last told.
    configured: Option<WindowConfigure>,
    pub shape: Shape,
    /// What the desktop says until its `configure` that ends it.
    coming: Shape,
    /// The desktop said its first shape, and before it whether it draws the title bar.
    shaped: bool,
    /// A frame that came before the desktop had the window.
    waiting: Option<WindowFrame>,
    /// The size of the frame shown, in pixels.
    pub size: (u32, u32),
    /// The title bar, where neither the app nor the desktop draws one.
    pub band: Option<Band>,
    pub icon: CaptionIcon,
}

/// A buffer of a guest's app, as the desktop knows it.
pub struct Image {
    buffer: WlBuffer,
    size: (u32, u32),
    /// The desktop may read it.
    held: bool,
    /// Its app is done with it.
    gone: bool,
}

/// `pixels` in the desktop's units, at a scale in 120ths.
pub fn units(pixels: u32, scale: u32) -> i32 {
    ((u64::from(pixels) * 120 + u64::from(scale) / 2) / u64::from(scale.max(1))) as i32
}

/// The desktop's `units` in pixels.
pub fn pixels(units: i32, scale: u32) -> u32 {
    ((units.max(0) as u64 * u64::from(scale) + 60) / 120) as u32
}

fn units_of(place: i32, scale: u32) -> i32 {
    (f64::from(place) * 120.0 / f64::from(scale.max(1))).round() as i32
}

fn pixels_of(place: i32, scale: u32) -> i32 {
    (f64::from(place) * f64::from(scale) / 120.0).round() as i32
}

impl Window {
    /// The title bar's height, in the desktop's units.
    pub fn band_height(&self) -> i32 {
        match &self.band {
            Some(band) if !self.shape.full_screen => band.height(),
            _ => 0,
        }
    }

    pub fn toplevel(&self) -> Option<&XdgToplevel> {
        match &self.role {
            Role::Toplevel { toplevel, .. } => Some(toplevel),
            Role::Popup { .. } => None,
        }
    }

    /// Whether the user may drag its edges, and no one but this process gives them.
    pub fn has_own_edges(&self) -> bool {
        let desktops = matches!(
            self.role,
            Role::Popup { .. }
                | Role::Toplevel {
                    desktop_draws: true,
                    ..
                }
        );
        let fixed = (self.told.window.as_ref()).is_some_and(|window| window.non_resizeable);
        !desktops && !fixed && !self.shape.maximized && !self.shape.full_screen
    }

    pub fn can_maximize(&self) -> bool {
        !(self.told.window.as_ref()).is_some_and(|window| window.non_resizeable)
    }

    /// The name the title bar shows.
    pub fn title(&self) -> &str {
        (self.told.window.as_ref()).map_or("", |window| window.label.as_str())
    }

    fn app(&self) -> &str {
        (self.told.window.as_ref()).map_or("", |window| window.package_name.as_str())
    }

    /// The size of the window's content, in the desktop's units.
    pub fn content(&self) -> (i32, i32) {
        (
            units(self.size.0, self.scale).max(1),
            units(self.size.1, self.scale).max(1),
        )
    }

    /// What the guest is told of the window now.
    fn configure(&self, number: u32) -> WindowConfigure {
        let shape = &self.shape;
        let mut told = WindowConfigure {
            window_id: self.id,
            maximized: shape.maximized,
            full_screen: shape.full_screen,
            tiled: shape.tiled,
            activated: shape.activated,
            resizing: shape.resizing,
            suspended: shape.suspended,
            scale_120: self.scale,
            display_id: number,
            ..Default::default()
        };
        match &self.role {
            Role::Toplevel { .. } => {
                let height = shape.size.1 - self.band_height();
                if shape.size.0 > 0 && height > 0 {
                    told.width = pixels(shape.size.0, self.scale);
                    told.height = pixels(height, self.scale);
                }
            }
            Role::Popup { place, .. } => {
                told.left = pixels_of(place.0, self.scale);
                told.top = pixels_of(place.1, self.scale);
            }
        }
        told
    }

    fn destroy(self) {
        if let Some(band) = self.band {
            band.destroy();
        }
        if let Some(fractional) = self.fractional {
            fractional.destroy();
        }
        self.viewport.destroy();
        match self.role {
            Role::Toplevel {
                toplevel,
                decoration,
                ..
            } => {
                if let Some(decoration) = decoration {
                    decoration.destroy();
                }
                toplevel.destroy();
            }
            Role::Popup { popup, .. } => popup.destroy(),
        }
        self.shell.destroy();
        self.surface.destroy();
    }
}

/// How the desktop is asked to place a popup, in its units, from the parent's window with its
/// title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placed {
    size: (i32, i32),
    beside: (i32, i32, i32, i32),
    anchor: Anchor,
    gravity: Gravity,
    offset: (i32, i32),
    adjust: ConstraintAdjustment,
}

/// Where `by` asks for a popup of `size` over a parent whose content is `content` units and has a
/// title bar `band` units high.
fn placed(by: &Popup, size: (i32, i32), content: (i32, i32), band: i32, scale: u32) -> Placed {
    let edge = |edge: i32| Edge::try_from(edge).unwrap_or_default();
    let (part, anchor, gravity, offset, adjust) = match &by.beside {
        Some(part) => (
            [part.left, part.top, part.right, part.bottom].map(|at| units_of(at, scale)),
            edge(by.anchor),
            edge(by.gravity),
            (units_of(by.offset_x, scale), units_of(by.offset_y, scale)),
            ConstraintAdjustment::from_bits_truncate(by.adjust),
        ),
        None => {
            let at = (units_of(by.left, scale), units_of(by.top, scale));
            (
                [at.0, at.1, at.0 + 1, at.1 + 1],
                Edge::TopLeft,
                Edge::BottomRight,
                (0, 0),
                ConstraintAdjustment::empty(),
            )
        }
    };
    // The part may not reach out of the parent; what is lost is made up for by the offset.
    let left = part[0].clamp(0, content.0 - 1);
    let top = part[1].clamp(0, content.1 - 1);
    let right = part[2].clamp(left + 1, content.0.max(left + 1));
    let bottom = part[3].clamp(top + 1, content.1.max(top + 1));
    let lost = |anchored: Edge| {
        use Edge::*;
        let across = match anchored {
            Left | TopLeft | BottomLeft => part[0] - left,
            Right | TopRight | BottomRight => part[2] - right,
            _ => (part[0] + part[2] - left - right) / 2,
        };
        let down = match anchored {
            Top | TopLeft | TopRight => part[1] - top,
            Bottom | BottomLeft | BottomRight => part[3] - bottom,
            _ => (part[1] + part[3] - top - bottom) / 2,
        };
        (across, down)
    };
    let (across, down) = lost(anchor);
    Placed {
        size: (size.0.max(1), size.1.max(1)),
        beside: (left, top + band, right - left, bottom - top),
        anchor: match anchor {
            Edge::Unspecified => Anchor::None,
            Edge::Top => Anchor::Top,
            Edge::Bottom => Anchor::Bottom,
            Edge::Left => Anchor::Left,
            Edge::Right => Anchor::Right,
            Edge::TopLeft => Anchor::TopLeft,
            Edge::BottomLeft => Anchor::BottomLeft,
            Edge::TopRight => Anchor::TopRight,
            Edge::BottomRight => Anchor::BottomRight,
        },
        gravity: match gravity {
            Edge::Unspecified => Gravity::None,
            Edge::Top => Gravity::Top,
            Edge::Bottom => Gravity::Bottom,
            Edge::Left => Gravity::Left,
            Edge::Right => Gravity::Right,
            Edge::TopLeft => Gravity::TopLeft,
            Edge::BottomLeft => Gravity::BottomLeft,
            Edge::TopRight => Gravity::TopRight,
            Edge::BottomRight => Gravity::BottomRight,
        },
        offset: (offset.0 + across, offset.1 + down),
        adjust,
    }
}

/// The edge a drag from inside the window takes.
pub fn resize_edge(edge: Edge) -> Option<ResizeEdge> {
    Some(match edge {
        Edge::Unspecified => return None,
        Edge::Top => ResizeEdge::Top,
        Edge::Bottom => ResizeEdge::Bottom,
        Edge::Left => ResizeEdge::Left,
        Edge::TopLeft => ResizeEdge::TopLeft,
        Edge::BottomLeft => ResizeEdge::BottomLeft,
        Edge::Right => ResizeEdge::Right,
        Edge::TopRight => ResizeEdge::TopRight,
        Edge::BottomRight => ResizeEdge::BottomRight,
    })
}

fn bounds(told: &WindowUpdated) -> (u32, u32) {
    let bounds = (told.window.as_ref())
        .and_then(|window| window.bounds)
        .unwrap_or_default();
    (
        (bounds.right - bounds.left).max(1) as u32,
        (bounds.bottom - bounds.top).max(1) as u32,
    )
}

impl State {
    /// The window a popup opens from, when the desktop has it.
    fn parent_of(&self, guest: u32, told: &WindowUpdated) -> Option<u32> {
        self.numbers.get(&(guest, told.parent_id)).copied()
    }

    pub(super) fn window_updated(&mut self, guest: u32, told: WindowUpdated) {
        let Some(id) = told.window.as_ref().map(|window| window.task_id) else {
            return;
        };
        match self.numbers.get(&(guest, id)).copied() {
            Some(number) => self.change_window(number, told),
            None => self.open_window(guest, id, told),
        }
    }

    fn open_window(&mut self, guest: u32, id: i32, told: WindowUpdated) {
        self.last_window += 1;
        let number = self.last_window;
        let qh = self.qh.clone();
        let parent = self.parent_of(guest, &told);
        // A menu of an X11 app that says no window opens from the one the user is in.
        let from = parent.or_else(|| {
            self.seat
                .keys_in
                .filter(|_| told.popup.is_some())
                .filter(|number| self.windows.get(number).is_some_and(|w| w.guest == guest))
        });
        let above = from.and_then(|from| Some((from, self.windows.get(&from)?)));
        let scale = above.map_or_else(|| self.usual_scale(), |(_, parent)| parent.scale);
        let globals = &self.globals;
        let surface = globals.compositor.create_surface(&qh, Is::Window(number));
        let shell = globals.shell.get_xdg_surface(&surface, &qh, number);
        let role = match (&told.popup, above) {
            (Some(by), Some((from, parent))) => {
                let positioner = self.positioner(by, &told, parent);
                let popup = shell.get_popup(Some(&parent.shell), &positioner, &qh, number);
                positioner.destroy();
                if !by.touchable {
                    let nowhere = globals.compositor.create_region(&qh, ());
                    surface.set_input_region(Some(&nowhere));
                    nowhere.destroy();
                }
                Role::Popup {
                    popup,
                    parent: from,
                    place: (0, 0),
                    by: *by,
                }
            }
            _ => Role::Toplevel {
                toplevel: shell.get_toplevel(&qh, number),
                decoration: None,
                desktop_draws: false,
            },
        };
        let viewport = globals.viewporter.get_viewport(&surface, &qh, ());
        let fractional = (globals.fractional.as_ref())
            .map(|manager| manager.get_fractional_scale(&surface, &qh, number));
        let size = bounds(&told);
        self.windows.insert(
            number,
            Window {
                guest,
                id,
                surface,
                shell,
                role,
                viewport,
                fractional,
                scale,
                told: WindowUpdated::default(),
                configured: None,
                shape: Shape::default(),
                coming: Shape::default(),
                shaped: false,
                waiting: None,
                size,
                band: None,
                icon: CaptionIcon::new(&[]),
            },
        );
        self.numbers.insert((guest, id), number);
        if let (Some(window), Some(manager)) =
            (self.windows.get_mut(&number), &self.globals.decorations)
        {
            if let Role::Toplevel {
                toplevel,
                decoration,
                ..
            } = &mut window.role
            {
                *decoration = Some(manager.get_toplevel_decoration(toplevel, &qh, number));
            }
        }
        self.change_window(number, told);
        self.show_icon(number);
        if let Some(window) = self.windows.get(&number) {
            // Without a buffer: the desktop answers with the window's first shape.
            window.surface.commit();
        }
    }

    /// The scale a window opens at, before the desktop says its own: the first monitor's.
    fn usual_scale(&self) -> u32 {
        (self.monitors().monitors.first())
            .map(|monitor| monitor.scale_120)
            .filter(|scale| *scale > 0)
            .unwrap_or(120)
    }

    fn positioner(&self, by: &Popup, told: &WindowUpdated, parent: &Window) -> XdgPositioner {
        let (width, height) = bounds(told);
        let place = placed(
            by,
            (units(width, parent.scale), units(height, parent.scale)),
            parent.content(),
            parent.band_height(),
            parent.scale,
        );
        let positioner = self.globals.shell.create_positioner(&self.qh, ());
        positioner.set_size(place.size.0, place.size.1);
        let (left, top, width, height) = place.beside;
        positioner.set_anchor_rect(left, top, width, height);
        positioner.set_anchor(place.anchor);
        positioner.set_gravity(place.gravity);
        positioner.set_offset(place.offset.0, place.offset.1);
        positioner.set_constraint_adjustment(place.adjust);
        if positioner.version() >= 3 {
            positioner.set_reactive();
        }
        positioner
    }

    /// Something about the window changed: the desktop is told what is new.
    fn change_window(&mut self, number: u32, told: WindowUpdated) {
        let parent = self.windows.get(&number).and_then(|window| {
            let parent = self.parent_of(window.guest, &told)?;
            self.windows.get(&parent)?.toplevel().cloned()
        });
        let distribution = self
            .windows
            .get(&number)
            .and_then(|window| self.peers.get(&window.guest))
            .map(|peer| peer.guest.distribution.clone())
            .unwrap_or_default();
        let moved = self.windows.get(&number).and_then(|window| {
            let Role::Popup {
                popup, parent, by, ..
            } = &window.role
            else {
                return None;
            };
            let wanted = told.popup.as_ref()?;
            let same = wanted == by && bounds(&told) == bounds(&window.told);
            // The first time it was placed as it was made.
            if same || window.told.window.is_none() || popup.version() < 3 {
                return None;
            }
            let parent = self.windows.get(parent)?;
            Some(self.positioner(wanted, &told, parent))
        });
        let Some(window) = self.windows.get_mut(&number) else {
            return;
        };
        let before = std::mem::replace(&mut window.told, told);
        let scale = window.scale;
        let band = window.band_height();
        match &mut window.role {
            Role::Popup { popup, by, .. } => {
                if let Some(positioner) = moved {
                    popup.reposition(&positioner, 0);
                    positioner.destroy();
                }
                if let Some(wanted) = &window.told.popup {
                    *by = *wanted;
                }
                return;
            }
            Role::Toplevel {
                toplevel,
                decoration,
                ..
            } => {
                let (Some(now), old) = (&window.told.window, before.window.as_ref()) else {
                    return;
                };
                if old.map(|old| &old.label) != Some(&now.label) {
                    toplevel.set_title(app_name(&now.label, is_sandbox()));
                }
                if old.map(|old| &old.package_name) != Some(&now.package_name) {
                    toplevel.set_app_id(desktop_id(&distribution, &now.package_name));
                }
                if old.is_none() || before.parent_id != window.told.parent_id {
                    toplevel.set_parent(parent.as_ref());
                }
                let limits = |window: &control::TaskUpdated| {
                    let side = |pixels: u32, band: i32| match pixels {
                        0 => 0,
                        pixels => units(pixels, scale) + band,
                    };
                    (
                        (side(window.min_width, 0), side(window.min_height, band)),
                        (side(window.max_width, 0), side(window.max_height, band)),
                    )
                };
                if old.map(limits) != Some(limits(now)) {
                    let (least, most) = limits(now);
                    toplevel.set_min_size(least.0, least.1);
                    toplevel.set_max_size(most.0, most.1);
                }
                if old.is_none() || before.app_draws_frame != window.told.app_draws_frame {
                    if let Some(decoration) = decoration {
                        decoration.set_mode(if window.told.app_draws_frame {
                            Mode::ClientSide
                        } else {
                            Mode::ServerSide
                        });
                    }
                }
            }
        }
        self.frame_window(number);
        self.repaint_band(number);
    }

    /// Gives the window a title bar of this process's own, or takes it away: it has one when the
    /// app draws none and the desktop does not either.
    fn frame_window(&mut self, number: u32) {
        let Some(window) = self.windows.get(&number) else {
            return;
        };
        let wants = match &window.role {
            Role::Popup { .. } => false,
            Role::Toplevel {
                decoration,
                desktop_draws,
                ..
            } => {
                // Until the desktop answers, it is taken to draw what it was asked to.
                let asked = decoration.is_some() && !window.shaped;
                !window.told.app_draws_frame && !desktop_draws && !asked
            }
        };
        if wants == window.band.is_some() {
            return;
        }
        let band = wants.then(|| {
            Band::new(
                &self.globals.compositor,
                &self.globals.subcompositor,
                &self.globals.viewporter,
                &window.surface,
                number,
                &self.qh,
            )
        });
        if let Some(window) = self.windows.get_mut(&number) {
            if let Some(old) = std::mem::replace(&mut window.band, band) {
                old.destroy();
            }
        }
    }

    pub(super) fn close_window(&mut self, number: u32) {
        // What opened from it goes first: the desktop lets no popup outlive its parent.
        let from_it: Vec<u32> = self
            .windows
            .iter()
            .filter(
                |(_, window)| matches!(window.role, Role::Popup { parent, .. } if parent == number),
            )
            .map(|(number, _)| *number)
            .collect();
        for popup in from_it {
            self.close_window(popup);
        }
        let Some(window) = self.windows.remove(&number) else {
            return;
        };
        self.numbers.remove(&(window.guest, window.id));
        self.seat_window_gone(number);
        window.destroy();
        self.images.retain(|(display, _), image| {
            if *display == number {
                image.buffer.destroy();
            }
            *display != number
        });
    }

    pub(super) fn app_described(&mut self, guest: u32, about: AppDescribed) {
        let Some(peer) = self.peers.get_mut(&guest) else {
            return;
        };
        let app = peer.apps.entry(about.app_id.clone()).or_default();
        if !about.name.is_empty() {
            app.name = about.name;
        }
        if about.icon_png.is_empty() {
            return;
        }
        app.icon = about.icon_png.to_vec();
        let its: Vec<u32> = self
            .windows
            .iter()
            .filter(|(_, window)| window.guest == guest && window.app() == about.app_id)
            .map(|(number, _)| *number)
            .collect();
        for number in its {
            self.show_icon(number);
            self.repaint_band(number);
        }
    }

    /// Gives the desktop the picture of the window's app, which its taskbar shows.
    fn show_icon(&mut self, number: u32) {
        let Some(window) = self.windows.get_mut(&number) else {
            return;
        };
        let icon = (self.peers.get(&window.guest))
            .and_then(|peer| peer.apps.get(window.app()))
            .map(|app| &app.icon)
            .filter(|icon| !icon.is_empty());
        let Some(icon) = icon else {
            return;
        };
        window.icon = CaptionIcon::new(icon);
        let (Some(manager), Role::Toplevel { toplevel, .. }) = (&self.globals.icons, &window.role)
        else {
            return;
        };
        let side = self.icon_side;
        let Some(picture) = CaptionIcon::new(icon).at(side).and_then(|bgra| {
            super::shm::picture(&self.globals.shm, &self.qh, (side, side), bgra).ok()
        }) else {
            return;
        };
        let given = manager.create_icon(&self.qh, ());
        given.add_buffer(&picture, 1);
        manager.set_icon(toplevel, Some(&given));
        given.destroy();
        picture.destroy();
    }

    /// The app asks something of its window, as if the user had done it.
    pub(super) fn window_call(&mut self, number: u32, call: Call) {
        let Some(window) = self.windows.get(&number) else {
            return;
        };
        let Some(toplevel) = window.toplevel() else {
            return;
        };
        let serial = self.seat.press;
        let band = window.band_height();
        match call {
            Call::Move(_) => {
                if let Some(seat) = &self.seat.seat {
                    toplevel._move(seat, serial);
                }
            }
            Call::Resize(edge) => {
                let edge = resize_edge(Edge::try_from(edge).unwrap_or_default());
                if let (Some(seat), Some(edge)) = (&self.seat.seat, edge) {
                    toplevel.resize(seat, serial, edge);
                }
            }
            Call::Maximize(true) => toplevel.set_maximized(),
            Call::Maximize(false) => toplevel.unset_maximized(),
            Call::FullScreen(true) => toplevel.set_fullscreen(None),
            Call::FullScreen(false) => toplevel.unset_fullscreen(),
            Call::Minimize(_) => toplevel.set_minimized(),
            Call::Menu(at) => {
                if let Some(seat) = &self.seat.seat {
                    toplevel.show_window_menu(
                        seat,
                        serial,
                        units_of(at.x, window.scale),
                        units_of(at.y, window.scale) + band,
                    );
                }
            }
            Call::Activate(_) => {
                let Some(activation) = &self.globals.activation else {
                    return;
                };
                // The desktop decides by what the user did last whether the window may come.
                let token = activation.get_activation_token(&self.qh, number);
                if let Some(seat) = &self.seat.seat {
                    token.set_serial(self.seat.serial, seat);
                }
                let from = (self.seat.keys_in).and_then(|number| self.windows.get(&number));
                if let Some(from) = from {
                    token.set_surface(&from.surface);
                }
                token.commit();
            }
        }
    }

    pub(super) fn buffer(&mut self, event: BufferEvent) {
        match event {
            BufferEvent::Image(about, memory) => self.add_image(about, memory),
            BufferEvent::Gone { display, image } => {
                if let Some(known) = self.images.get_mut(&(display, image)) {
                    known.gone = true;
                    if !known.held {
                        known.buffer.destroy();
                        self.images.remove(&(display, image));
                    }
                }
            }
            BufferEvent::Frame(frame) => self.present(frame),
        }
    }

    fn add_image(&mut self, about: WindowImage, memory: OwnedFd) {
        let at = (about.display_id, about.image);
        if !self.windows.contains_key(&about.display_id) {
            return;
        }
        // The desktop ends the whole connection over a buffer it cannot show.
        if let Err(why) = buffers::check_image(&about, &memory, &self.formats) {
            eprintln!("dsl-hostd: a buffer of an app is not shown: {why}");
            return;
        }
        let params = self.globals.dmabuf.create_params(&self.qh, ());
        for (at, plane) in about.planes.iter().enumerate() {
            params.add(
                memory.as_fd(),
                at as u32,
                plane.offset,
                plane.stride,
                (about.modifier >> 32) as u32,
                about.modifier as u32,
            );
        }
        let buffer = params.create_immed(
            about.width as i32,
            about.height as i32,
            about.fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            &self.qh,
            at,
        );
        params.destroy();
        let image = Image {
            buffer,
            size: (about.width, about.height),
            held: false,
            gone: false,
        };
        if let Some(old) = self.images.insert(at, image) {
            old.buffer.destroy();
        }
    }

    fn image_released(&mut self, at: (u32, u32), buffer: &WlBuffer) {
        let Some(image) = self
            .images
            .get_mut(&at)
            .filter(|image| image.buffer == *buffer)
        else {
            return;
        };
        image.held = false;
        if image.gone {
            buffer.destroy();
            self.images.remove(&at);
        }
        self.tell_released(at);
    }

    fn tell_released(&self, (display, image): (u32, u32)) {
        if let Some(window) = self.windows.get(&display) {
            self.tell(
                window.guest,
                Body::BufferReleased(BufferReleased {
                    display_id: display,
                    image,
                }),
            );
        }
    }

    /// Shows a frame of a window. One that comes before the desktop has the window waits.
    fn present(&mut self, frame: WindowFrame) {
        let number = frame.display_id;
        let Some(window) = self.windows.get_mut(&number) else {
            return;
        };
        if window.configured.is_none() {
            let over = window.waiting.replace(frame).map(|old| old.image);
            if let Some(old) = over.filter(|old| *old != frame.image) {
                self.tell_released((number, old));
            }
            return;
        }
        let Some(image) = self.images.get_mut(&(number, frame.image)) else {
            return;
        };
        let width = frame.width.clamp(1, image.size.0.max(1));
        let height = frame.height.clamp(1, image.size.1.max(1));
        let resized = window.size != (width, height);
        window.size = (width, height);
        let (across, down) = window.content();
        window
            .viewport
            .set_source(0.0, 0.0, f64::from(width), f64::from(height));
        window.viewport.set_destination(across, down);
        image.held = true;
        window.surface.attach(Some(&image.buffer), 0, 0);
        match frame.damage.filter(|_| !resized) {
            Some(part) => window.surface.damage_buffer(
                part.left,
                part.top,
                (part.right - part.left).max(0),
                (part.bottom - part.top).max(0),
            ),
            None => window.surface.damage_buffer(0, 0, i32::MAX, i32::MAX),
        }
        if let Some(presentation) = &self.globals.presentation {
            presentation.feedback(&window.surface, &self.qh, number);
        }
        let band = window.band_height();
        window
            .shell
            .set_window_geometry(0, -band, across, down + band);
        if resized {
            self.paint_band(number);
        }
        if let Some(window) = self.windows.get(&number) {
            window.surface.commit();
        }
    }

    /// The desktop said all of the window's new shape.
    fn shaped(&mut self, number: u32, serial: u32) {
        let Some(window) = self.windows.get_mut(&number) else {
            return;
        };
        window.shell.ack_configure(serial);
        let first = !std::mem::replace(&mut window.shaped, true);
        let framed = window.shape.full_screen != window.coming.full_screen;
        let active = window.shape.activated != window.coming.activated
            || window.shape.maximized != window.coming.maximized;
        window.shape = window.coming;
        // A title bar takes its height from the app's, so it is there before the app is told.
        self.frame_window(number);
        self.tell_shape(number);
        if first || framed || active {
            self.paint_band(number);
        }
        let waiting = (self.windows.get_mut(&number)).and_then(|window| window.waiting.take());
        match waiting {
            Some(frame) => self.present(frame),
            None if !first => {
                if let Some(window) = self.windows.get(&number) {
                    window.surface.commit();
                }
            }
            None => {}
        }
    }

    /// Tells the guest what its window is now, when that is something new.
    pub(super) fn tell_shape(&mut self, number: u32) {
        let Some(window) = self.windows.get_mut(&number) else {
            return;
        };
        let now = window.configure(number);
        if window.configured.as_ref() == Some(&now) {
            return;
        }
        window.configured = Some(now);
        let guest = window.guest;
        self.tell(guest, Body::WindowConfigure(now));
    }

    fn rescaled(&mut self, number: u32, scale: u32) {
        let Some(window) = self.windows.get_mut(&number) else {
            return;
        };
        if scale == 0 || window.scale == scale {
            return;
        }
        window.scale = scale;
        if window.configured.is_some() {
            self.tell_shape(number);
            self.repaint_band(number);
        }
    }
}

/// The states a toplevel is said to have, which are numbers in a row of bytes.
fn read_states(bytes: &[u8], shape: &mut Shape) {
    use xdg_toplevel::State as Is;
    for state in bytes.chunks_exact(4) {
        let number = u32::from_ne_bytes([state[0], state[1], state[2], state[3]]);
        match Is::try_from(number) {
            Ok(Is::Maximized) => shape.maximized = true,
            Ok(Is::Fullscreen) => shape.full_screen = true,
            Ok(Is::Resizing) => shape.resizing = true,
            Ok(Is::Activated) => shape.activated = true,
            Ok(Is::TiledLeft | Is::TiledRight | Is::TiledTop | Is::TiledBottom) => {
                shape.tiled = true
            }
            Ok(Is::Suspended) => shape.suspended = true,
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, u32> for State {
    fn event(
        state: &mut Self,
        _: &XdgSurface,
        event: xdg_surface::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            state.shaped(*number, serial);
        }
    }
}

impl Dispatch<XdgToplevel, u32> for State {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(window) = state.windows.get_mut(number) else {
            return;
        };
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                let mut shape = Shape {
                    size: (width, height),
                    ..Default::default()
                };
                read_states(&states, &mut shape);
                window.coming = shape;
            }
            // The app may have something to ask first, so its window stays until it closes it.
            xdg_toplevel::Event::Close => {
                let (guest, task_id) = (window.guest, window.id);
                state.tell(guest, Body::CloseWindow(control::CloseTask { task_id }));
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgPopup, u32> for State {
    fn event(
        state: &mut Self,
        _: &XdgPopup,
        event: xdg_popup::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let parents_band = state
            .windows
            .get(number)
            .and_then(|window| match &window.role {
                Role::Popup { parent, .. } => state.windows.get(parent),
                Role::Toplevel { .. } => None,
            })
            .map_or(0, Window::band_height);
        let Some(window) = state.windows.get_mut(number) else {
            return;
        };
        match event {
            xdg_popup::Event::Configure { x, y, .. } => {
                if let Role::Popup { place, .. } = &mut window.role {
                    *place = (x, y - parents_band);
                }
            }
            xdg_popup::Event::PopupDone => {
                let (guest, task_id) = (window.guest, window.id);
                state.tell(guest, Body::CloseWindow(control::CloseTask { task_id }));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZxdgToplevelDecorationV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgToplevelDecorationV1,
        event: zxdg_toplevel_decoration_v1::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zxdg_toplevel_decoration_v1::Event::Configure { mode } = event else {
            return;
        };
        if let Some(Window {
            role: Role::Toplevel { desktop_draws, .. },
            ..
        }) = state.windows.get_mut(number)
        {
            *desktop_draws = mode == WEnum::Value(Mode::ServerSide);
        }
    }
}

impl Dispatch<WlSurface, Is> for State {
    fn event(
        state: &mut Self,
        _: &WlSurface,
        event: wl_surface::Event,
        is: &Is,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Only a desktop that has no scales between the whole ones says it here.
        if state.globals.fractional.is_some() {
            return;
        }
        if let (wl_surface::Event::PreferredBufferScale { factor }, Is::Window(number)) =
            (event, is)
        {
            state.rescaled(*number, factor.max(1) as u32 * 120);
        }
    }
}

impl Dispatch<WpFractionalScaleV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.rescaled(*number, scale);
        }
    }
}

impl Dispatch<WlBuffer, (u32, u32)> for State {
    fn event(
        state: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        at: &(u32, u32),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            state.image_released(*at, buffer);
        }
    }
}

impl Dispatch<WpPresentationFeedback, u32> for State {
    fn event(
        state: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wp_presentation_feedback::Event::Presented {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
            refresh,
            ..
        } = event
        else {
            return;
        };
        let (Some(clock), Some(window)) = (state.clock, state.windows.get(number)) else {
            return;
        };
        // An output that refreshes when it is given a frame has no period to tell.
        if refresh == 0 {
            return;
        }
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: writes one local structure.
        if unsafe { libc::clock_gettime(clock as libc::clockid_t, &mut now) } != 0 {
            return;
        }
        let shown = (i64::from(tv_sec_hi) << 32 | i64::from(tv_sec_lo)) * 1_000_000_000
            + i64::from(tv_nsec);
        let now = now.tv_sec * 1_000_000_000 + now.tv_nsec;
        state.tell(
            window.guest,
            Body::DisplayVsync(control::DisplayVsync {
                since_vblank_ns: (now - shown).max(0),
                period_ns: i64::from(refresh),
            }),
        );
    }
}

impl Dispatch<XdgActivationTokenV1, u32> for State {
    fn event(
        state: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let xdg_activation_token_v1::Event::Done { token: name } = event else {
            return;
        };
        token.destroy();
        if let (Some(activation), Some(window)) =
            (&state.globals.activation, state.windows.get(number))
        {
            activation.activate(name, &window.surface);
        }
    }
}

delegate_noop!(State: ignore WpViewport);
delegate_noop!(State: ignore WlRegion);
delegate_noop!(State: ignore XdgPositioner);
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(State: ignore XdgToplevelIconV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr4_a_size_goes_to_pixels_and_back_unchanged() {
        for scale in [120, 150, 180, 210, 240, 300] {
            for side in [1, 2, 799, 800, 1279, 1920] {
                assert_eq!(units(pixels(side, scale), scale), side, "at {scale}");
            }
        }
    }

    #[test]
    fn lfr4_a_menu_keeps_the_side_its_app_asked_for() {
        let by = Popup {
            touchable: true,
            beside: Some(control::Rect {
                left: 30,
                top: 0,
                right: 120,
                bottom: 45,
            }),
            anchor: Edge::BottomLeft as i32,
            gravity: Edge::BottomRight as i32,
            offset_y: 3,
            adjust: 9,
            ..Default::default()
        };
        // At 150%, under a title bar 32 units high.
        let place = placed(&by, (200, 300), (800, 600), 32, 180);
        assert_eq!(place.beside, (20, 32, 60, 30));
        assert_eq!(
            (place.anchor, place.gravity),
            (Anchor::BottomLeft, Gravity::BottomRight)
        );
        assert_eq!(place.offset, (0, 2));
        assert_eq!(
            place.adjust,
            ConstraintAdjustment::SlideX | ConstraintAdjustment::FlipY
        );
    }

    #[test]
    fn lfr4_a_popup_outside_its_parent_is_asked_for_from_inside_it() {
        let by = Popup {
            left: -40,
            top: 700,
            ..Default::default()
        };
        let place = placed(&by, (10, 10), (800, 600), 0, 120);
        assert_eq!(place.beside, (0, 599, 1, 1));
        assert_eq!(place.offset, (-40, 101));
    }

    #[test]
    fn lfr4_the_desktops_states_are_read_from_their_numbers() {
        let bytes: Vec<u8> = [1u32, 4, 5, 99]
            .iter()
            .flat_map(|state| state.to_ne_bytes())
            .collect();
        let mut shape = Shape::default();
        read_states(&bytes, &mut shape);
        assert!(shape.maximized && shape.activated && shape.tiled);
        assert!(!shape.full_screen && !shape.resizing && !shape.suspended);
    }
}
