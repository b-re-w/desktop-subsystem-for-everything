//! The title bar of a window whose app draws none, on a desktop that draws none either (GNOME).
//! It is a surface of its own above the content, so the app's buffer is shown as it is.

use dsx_base::dbus::{proxy, PORTAL, PORTAL_PATH};
use dsx_base::sandbox::app_name;
use dsx_window::compositor::caption::{
    CaptionButton, CaptionHit, CaptionLayout, CaptionState, CaptionTone, TitleBarHit, DARK_SURFACE,
    LIGHT_SURFACE, TITLE_TEXT_AT_100,
};
use dsx_window::compositor::drawn_title_bar::{place_text, BandArt, TitleBar};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, QueueHandle};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;
use zbus::zvariant::OwnedValue;

use crate::integration::is_sandbox;

use super::window::{pixels, Is};
use super::{Door, Event, State};

/// The title bar's height, in the desktop's units.
const HEIGHT: i32 = 32;

/// How near a window's edge a press resizes it, and how near two edges it takes both.
const EDGE: f64 = 6.0;
const CORNER: f64 = 16.0;

pub struct Band {
    surface: WlSurface,
    part: WlSubsurface,
    viewport: WpViewport,
    pub state: CaptionState,
}

impl Band {
    pub fn new(
        compositor: &WlCompositor,
        parts: &WlSubcompositor,
        viewporter: &WpViewporter,
        window: &WlSurface,
        number: u32,
        qh: &QueueHandle<State>,
    ) -> Band {
        let surface = compositor.create_surface(qh, Is::Band(number));
        let part = parts.get_subsurface(&surface, window, qh, ());
        // It changes with the window's content, so neither is ever shown without the other.
        part.set_position(0, -HEIGHT);
        let viewport = viewporter.get_viewport(&surface, qh, ());
        Band {
            surface,
            part,
            viewport,
            state: CaptionState::default(),
        }
    }

    pub fn height(&self) -> i32 {
        HEIGHT
    }

    pub fn destroy(self) {
        self.viewport.destroy();
        self.part.destroy();
        self.surface.destroy();
    }
}

/// The band `width` units wide at a scale in 120ths.
fn layout(width: i32, scale: u32, maximize: bool) -> CaptionLayout {
    let dpi = scale * 96 / 120;
    let layout = CaptionLayout::new(pixels(width, scale), pixels(HEIGHT, scale), dpi, 0);
    if maximize {
        layout
    } else {
        layout.without_maximize()
    }
}

/// The part of the title bar a point is on, in the desktop's units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandPart {
    Drag,
    Menu,
    Button(CaptionButton),
}

pub fn band_part(width: i32, scale: u32, maximize: bool, x: f64, y: f64) -> BandPart {
    let at = |units: f64| (units * f64::from(scale) / 120.0) as i32;
    match TitleBar::default().hit(&layout(width, scale, maximize), at(x), at(y)) {
        TitleBarHit::SystemMenu => BandPart::Menu,
        TitleBarHit::Window(CaptionHit::Button(button)) => BandPart::Button(button),
        _ => BandPart::Drag,
    }
}

/// The edge a point of a window `size` units large takes hold of; `None` inside it.
pub fn edge_at(size: (i32, i32), x: f64, y: f64) -> Option<ResizeEdge> {
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    let within = |reach: f64| {
        (
            x < reach,
            x >= width - reach,
            y < reach,
            y >= height - reach,
        )
    };
    let (left, right, top, bottom) = within(EDGE);
    if !(left || right || top || bottom) {
        return None;
    }
    let (near_left, near_right, near_top, near_bottom) = within(CORNER);
    Some(match (near_left, near_right, near_top, near_bottom) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (_, true, true, _) => ResizeEdge::TopRight,
        (true, _, _, true) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        _ if left => ResizeEdge::Left,
        _ if right => ResizeEdge::Right,
        _ if top => ResizeEdge::Top,
        _ => ResizeEdge::Bottom,
    })
}

impl State {
    /// Draws the title bar of a window that has one, to be shown with the window's next commit.
    pub(super) fn paint_band(&mut self, number: u32) {
        let dark = *self
            .dark
            .get_or_insert_with(|| follow_look(self.door.clone()));
        let Some(window) = self.windows.get_mut(&number) else {
            return;
        };
        let width = window.content().0;
        let (scale, maximize) = (window.scale, window.can_maximize());
        let title = app_name(window.title(), is_sandbox());
        let shape = window.shape;
        let Some(band) = &mut window.band else {
            return;
        };
        if shape.full_screen {
            band.surface.attach(None, 0, 0);
            band.surface.commit();
            return;
        }
        band.state.maximized = shape.maximized;
        band.state.active = shape.activated;
        let layout = layout(width, scale, maximize);
        let name = (layout.title_rect().zip(self.text.as_ref())).and_then(|(rect, text)| {
            let size = f64::from(TITLE_TEXT_AT_100) * f64::from(scale) / 120.0;
            let line = text.line(&title, size, Some(rect.2))?;
            Some(place_text(&line, rect.2, rect.3))
        });
        let (tone, fill) = if dark {
            (CaptionTone::LightGlyphs, DARK_SURFACE)
        } else {
            (CaptionTone::DarkGlyphs, LIGHT_SURFACE)
        };
        let rows = TitleBar::default().paint(
            &layout,
            scale * 96 / 120,
            tone,
            &band.state,
            BandArt {
                icon: (window.icon.at(layout.icon)).filter(|_| layout.icon_rect().is_some()),
                title: name.as_deref(),
                fill: Some(fill),
            },
        );
        let size = (layout.width, layout.height);
        match super::shm::picture(&self.globals.shm, &self.qh, size, &rows) {
            Ok(picture) => {
                band.viewport.set_destination(width, HEIGHT);
                band.surface.attach(Some(&picture), 0, 0);
                band.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
                band.surface.commit();
            }
            Err(error) => eprintln!("dsl-hostd: a title bar is not drawn: {error}"),
        }
    }

    /// Draws the title bar anew and shows it.
    pub(super) fn repaint_band(&mut self, number: u32) {
        self.paint_band(number);
        if let Some(window) = self.windows.get(&number) {
            window.surface.commit();
        }
    }

    /// The user chose light or dark for the desktop.
    pub(super) fn look_changed(&mut self, dark: bool) {
        if self.dark.replace(dark) == Some(dark) {
            return;
        }
        let banded: Vec<u32> = (self.windows.iter())
            .filter(|(_, window)| window.band.is_some())
            .map(|(number, _)| *number)
            .collect();
        for number in banded {
            self.repaint_band(number);
        }
    }
}

const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const SCHEME: &str = "color-scheme";

/// Whether the desktop's `color-scheme` is dark.
fn is_dark(value: &OwnedValue) -> bool {
    let number = |value: &zbus::zvariant::Value<'_>| value.downcast_ref::<u32>().ok();
    // `Read` puts the value in a variant of its own.
    let inner = value.downcast_ref::<zbus::zvariant::Value<'_>>().ok();
    number(value).or_else(|| number(&inner?)) == Some(1)
}

/// Whether the desktop is dark now, and from now on tells `door` when that changes.
fn follow_look(door: Door) -> bool {
    let settings = || {
        let connection = zbus::blocking::Connection::session().ok()?;
        let settings = proxy(&connection, PORTAL, PORTAL_PATH.into(), SETTINGS).ok()?;
        let changes = settings
            .receive_signal_with_args("SettingChanged", &[(0, APPEARANCE), (1, SCHEME)])
            .ok()?;
        let now: OwnedValue = settings.call("Read", &(APPEARANCE, SCHEME)).ok()?;
        Some((changes, is_dark(&now)))
    };
    // A desktop without the portal's settings is taken to be light, as apps take it.
    let Some((changes, now)) = settings() else {
        return false;
    };
    let _ = std::thread::Builder::new()
        .name("dsl-look".into())
        .spawn(move || {
            for change in changes {
                let body = change.body();
                if let Ok((_, _, value)) = body.deserialize::<(String, String, OwnedValue)>() {
                    door.send(Event::Dark(is_dark(&value)));
                }
            }
        });
    now
}

delegate_noop!(State: ignore WlSubsurface);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr4_a_drawn_title_bar_has_the_hosts_buttons() {
        for scale in [120, 180, 240] {
            let part = |x: f64| band_part(800, scale, true, x, 10.0);
            assert_eq!(part(790.0), BandPart::Button(CaptionButton::Close));
            assert_eq!(part(740.0), BandPart::Button(CaptionButton::Maximize));
            assert_eq!(part(690.0), BandPart::Button(CaptionButton::Minimize));
            assert_eq!(part(400.0), BandPart::Drag);
        }
        // A window of one size has nothing to maximize.
        assert_eq!(
            band_part(800, 120, false, 740.0, 10.0),
            BandPart::Button(CaptionButton::Minimize)
        );
    }

    #[test]
    fn lfr4_a_window_is_sized_by_its_edges_and_corners() {
        let at = |x, y| edge_at((400, 300), x, y);
        assert_eq!(at(200.0, 150.0), None);
        assert_eq!(at(1.0, 150.0), Some(ResizeEdge::Left));
        assert_eq!(at(200.0, 299.0), Some(ResizeEdge::Bottom));
        assert_eq!(at(399.0, 290.0), Some(ResizeEdge::BottomRight));
        assert_eq!(at(12.0, 2.0), Some(ResizeEdge::TopLeft));
        assert_eq!(at(12.0, 12.0), None);
    }
}
