//! What the user does in the windows, for the guests: the pointer, touch, the keyboard with its
//! layout, and the input method.

use std::collections::HashMap;
use std::os::fd::OwnedFd;

use dsl_windows_protocol::types::envelope::Body;
use dsl_windows_protocol::types::{
    CursorImage, CursorShape, KeyPressed, KeyboardLayout, LayoutKey, WindowCursor,
};
use dsx_protocol::control::{self, PointerAction, PointerTool};
use dsx_window::compositor::caption::CaptionButton;
use dsx_window::ime::ImeEditor;
use dsx_window::input::seat_keys::evdev_key;
use dsx_window::input::seat_pointer::{evdev_button, Scroll};
use dsx_window::input::text_input_v3::{content_type, TextInputV3};
use dsx_window::input::xkb;
use dsx_window::keys::meta;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_keyboard::{self, WlKeyboard},
    wl_pointer::{self, WlPointer},
    wl_seat::{self, WlSeat},
    wl_surface::WlSurface,
    wl_touch::{self, WlTouch},
};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
    zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2::ZwpTabletManagerV2, zwp_tablet_seat_v2::ZwpTabletSeatV2,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;

use super::title_bar::{band_part, edge_at, BandPart};
use super::window::{units, Is};
use super::State;

/// Two presses this near in time and place are a double click.
const DOUBLE_CLICK_MS: u32 = 400;
const DOUBLE_CLICK_REACH: f64 = 4.0;

/// The keys that change what others mean, which count though they went down elsewhere.
const MODIFIERS: [u32; 8] = [
    evdev_key::LEFTCTRL,
    evdev_key::LEFTSHIFT,
    evdev_key::RIGHTSHIFT,
    evdev_key::LEFTALT,
    evdev_key::RIGHTCTRL,
    evdev_key::RIGHTALT,
    evdev_key::LEFTMETA,
    evdev_key::RIGHTMETA,
];

/// A press on a title bar this process draws.
struct BandPress {
    window: u32,
    part: BandPart,
    at: (f64, f64),
    serial: u32,
}

struct Held {
    window: u32,
    locked: ZwpLockedPointerV1,
    relative: ZwpRelativePointerV1,
}

/// A text field of a window, as its app says.
struct Field {
    input: TextInputV3,
    editor: ImeEditor,
    cursor: Option<control::Rect>,
}

/// A cursor an app drew, on a surface of its own.
struct Picture {
    surface: WlSurface,
    viewport: WpViewport,
}

pub struct Seat {
    pub seat: Option<WlSeat>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    touch: Option<WlTouch>,
    /// Its pens come by themselves.
    _tablets: Option<ZwpTabletSeatV2>,
    pub(super) pen: super::pen::Held,
    pub(super) shapes: Option<WpCursorShapeManagerV1>,
    shape: Option<WpCursorShapeDeviceV1>,
    picture: Option<Picture>,
    pen_picture: Option<Picture>,
    constraints: Option<ZwpPointerConstraintsV1>,
    relatives: Option<ZwpRelativePointerManagerV1>,
    held: Option<Held>,
    /// The windows whose apps want the pointer held.
    wants_held: Vec<u32>,
    text: Option<ZwpTextInputV3>,
    fields: HashMap<u32, Field>,

    /// The newest serial of any input, and of a press.
    pub serial: u32,
    pub press: u32,
    /// The surface the pointer is over, where, and the serial of its coming.
    over: Option<Is>,
    at: (f64, f64),
    came: u32,
    /// The window the pointer pressed in last.
    pub pressed_in: Option<u32>,
    /// The buttons down, as the guest counts them.
    buttons: u32,
    scroll: Scroll,
    /// The edge the pointer shows it would take.
    edge: Option<ResizeEdge>,
    band_press: Option<BandPress>,
    last_click: Option<(u32, u32, (f64, f64))>,
    cursors: HashMap<u32, WindowCursor>,
    fingers: HashMap<i32, (u32, (f64, f64))>,

    keys: Option<xkb::Keyboard>,
    group: u32,
    locks: u32,
    repeat: (i32, i32),
    /// What the guests type with.
    pub layout: Option<KeyboardLayout>,
    /// The window that has the keyboard.
    pub keys_in: Option<u32>,
    down: Vec<u32>,
}

impl Seat {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<State>) -> Seat {
        let seat: Option<WlSeat> = globals.bind(qh, 5..=8, ()).ok();
        let texts: Option<ZwpTextInputManagerV3> = globals.bind(qh, 1..=1, ()).ok();
        let text = (texts.as_ref().zip(seat.as_ref()))
            .map(|(texts, seat)| texts.get_text_input(seat, qh, ()));
        let tablets: Option<ZwpTabletManagerV2> = globals.bind(qh, 1..=1, ()).ok();
        let tablets = (tablets.as_ref().zip(seat.as_ref()))
            .map(|(tablets, seat)| tablets.get_tablet_seat(seat, qh, ()));
        Seat {
            seat,
            _tablets: tablets,
            pen: super::pen::Held::default(),
            pointer: None,
            keyboard: None,
            touch: None,
            shapes: globals.bind(qh, 1..=1, ()).ok(),
            shape: None,
            picture: None,
            pen_picture: None,
            constraints: globals.bind(qh, 1..=1, ()).ok(),
            relatives: globals.bind(qh, 1..=1, ()).ok(),
            held: None,
            wants_held: Vec::new(),
            text,
            fields: HashMap::new(),
            serial: 0,
            press: 0,
            over: None,
            at: (0.0, 0.0),
            came: 0,
            pressed_in: None,
            buttons: 0,
            scroll: Scroll::default(),
            edge: None,
            band_press: None,
            last_click: None,
            cursors: HashMap::new(),
            fingers: HashMap::new(),
            keys: xkb::Keyboard::new()
                .map_err(|why| eprintln!("dsl-hostd: the keyboard's layout is not read: {why}"))
                .ok(),
            group: 0,
            locks: 0,
            repeat: (25, 600),
            layout: None,
            keys_in: None,
            down: Vec::new(),
        }
    }
}

/// The button of the guest's set for one of the desktop's.
fn button_bit(code: u32) -> Option<u32> {
    Some(match code {
        evdev_button::LEFT => 1,
        evdev_button::RIGHT => 2,
        evdev_button::MIDDLE => 4,
        evdev_button::SIDE | evdev_button::BACK => 8,
        evdev_button::EXTRA | evdev_button::FORWARD => 16,
        _ => return None,
    })
}

fn edge_shape(edge: ResizeEdge) -> Shape {
    match edge {
        ResizeEdge::Top => Shape::NResize,
        ResizeEdge::Bottom => Shape::SResize,
        ResizeEdge::Left => Shape::WResize,
        ResizeEdge::Right => Shape::EResize,
        ResizeEdge::TopLeft => Shape::NwResize,
        ResizeEdge::TopRight => Shape::NeResize,
        ResizeEdge::BottomLeft => Shape::SwResize,
        ResizeEdge::BottomRight => Shape::SeResize,
        _ => Shape::Default,
    }
}

impl State {
    /// The window's own pixels of a point in the desktop's units.
    pub(super) fn point(&self, number: u32, at: (f64, f64)) -> Option<(f32, f32)> {
        let scale = f64::from(self.windows.get(&number)?.scale) / 120.0;
        Some(((at.0 * scale) as f32, (at.1 * scale) as f32))
    }

    pub(super) fn tell_pointer(
        &self,
        number: u32,
        tool: PointerTool,
        mut event: control::PointerEvent,
    ) {
        let Some(window) = self.windows.get(&number) else {
            return;
        };
        event.task_id = window.id;
        event.tool = tool as i32;
        self.tell(window.guest, Body::Pointer(event));
    }

    fn mouse(&self, number: u32, action: PointerAction) {
        let Some((x, y)) = self.point(number, self.seat.at) else {
            return;
        };
        let event = control::PointerEvent {
            action: action as i32,
            x,
            y,
            buttons: self.seat.buttons,
            pressure: if self.seat.buttons == 0 { 0.0 } else { 1.0 },
            ..Default::default()
        };
        self.tell_pointer(number, PointerTool::Mouse, event);
    }

    /// The edge the pointer is on, for a window nobody else gives edges.
    pub(super) fn edge_under(&self, is: Is, at: (f64, f64)) -> Option<ResizeEdge> {
        let (number, down) = match is {
            Is::Window(number) => (number, true),
            Is::Band(number) => (number, false),
            Is::Picture => return None,
        };
        let window = self.windows.get(&number).filter(|w| w.has_own_edges())?;
        let (width, height) = window.content();
        let band = window.band_height();
        let y = if down { at.1 + f64::from(band) } else { at.1 };
        edge_at((width, height + band), at.0, y)
    }

    pub(super) fn band_under(&self, number: u32, at: (f64, f64)) -> Option<BandPart> {
        let window = self.windows.get(&number)?;
        let width = window.content().0;
        Some(band_part(
            width,
            window.scale,
            window.can_maximize(),
            at.0,
            at.1,
        ))
    }

    pub(super) fn hover_band(&mut self, number: u32, part: Option<BandPart>) {
        let pressed = (self.seat.band_press.as_ref())
            .filter(|press| press.window == number)
            .and_then(|press| match press.part {
                BandPart::Button(button) => Some(button),
                _ => None,
            });
        let hovered = match part {
            Some(BandPart::Button(button)) => Some(button),
            _ => None,
        };
        let Some(band) = (self.windows.get_mut(&number)).and_then(|w| w.band.as_mut()) else {
            return;
        };
        let pressed = pressed.filter(|button| hovered == Some(*button));
        if (band.state.hovered, band.state.pressed) == (hovered, pressed) {
            return;
        }
        band.state.hovered = hovered;
        band.state.pressed = pressed;
        self.repaint_band(number);
    }

    fn pointer_moved(&mut self) {
        let Some(over) = self.seat.over else { return };
        let at = self.seat.at;
        if let (Some(press), true) = (&self.seat.band_press, self.seat.buttons != 0) {
            let (window, serial) = (press.window, press.serial);
            let far = (at.0 - press.at.0).hypot(at.1 - press.at.1) > DOUBLE_CLICK_REACH;
            if far && press.part == BandPart::Drag {
                self.seat.band_press = None;
                self.seat.buttons = 0;
                self.move_window(window, serial);
            } else if matches!(over, Is::Band(_)) {
                let part = self.band_under(window, at);
                self.hover_band(window, part);
            }
            return;
        }
        let edge = match over {
            Is::Window(_) if self.seat.buttons != 0 => None,
            _ => self.edge_under(over, at),
        };
        if edge != self.seat.edge {
            self.seat.edge = edge;
            self.show_cursor();
        }
        match over {
            Is::Window(number) => {
                let action = if self.seat.buttons == 0 {
                    PointerAction::HoverMove
                } else {
                    PointerAction::Move
                };
                self.mouse(number, action);
            }
            Is::Band(number) => {
                let part = self.band_under(number, at);
                self.hover_band(number, part);
            }
            Is::Picture => {}
        }
    }

    fn move_window(&self, number: u32, serial: u32) {
        let window = self
            .windows
            .get(&number)
            .and_then(|window| window.toplevel());
        if let (Some(window), Some(seat)) = (window, &self.seat.seat) {
            window._move(seat, serial);
        }
    }

    fn pointer_button(&mut self, serial: u32, time: u32, code: u32, down: bool) {
        let (Some(over), Some(bit)) = (self.seat.over, button_bit(code)) else {
            return;
        };
        let at = self.seat.at;
        let before = self.seat.buttons;
        if down {
            self.seat.press = serial;
            if before == 0 {
                if let Some(edge) = self.edge_under(over, at).filter(|_| bit == 1) {
                    self.resize_window(over, serial, edge);
                    return;
                }
            }
            self.seat.buttons |= bit;
        } else {
            if before & bit == 0 {
                return;
            }
            self.seat.buttons &= !bit;
        }
        match over {
            Is::Window(number) => {
                if down {
                    self.seat.pressed_in = Some(number);
                }
                let action = match (before, self.seat.buttons) {
                    (0, _) => PointerAction::Down,
                    (_, 0) => PointerAction::Up,
                    _ => PointerAction::Move,
                };
                self.mouse(number, action);
            }
            Is::Band(number) if down => self.band_pressed(number, serial, time, bit, at),
            Is::Band(number) => self.band_released(number, at),
            Is::Picture => {}
        }
    }

    pub(super) fn resize_window(&mut self, over: Is, serial: u32, edge: ResizeEdge) {
        let (Is::Window(number) | Is::Band(number)) = over else {
            return;
        };
        let window = self
            .windows
            .get(&number)
            .and_then(|window| window.toplevel());
        if let (Some(window), Some(seat)) = (window, &self.seat.seat) {
            window.resize(seat, serial, edge);
        }
    }

    fn band_pressed(&mut self, number: u32, serial: u32, time: u32, bit: u32, at: (f64, f64)) {
        let Some(part) = self.band_under(number, at) else {
            return;
        };
        if bit == 2 || (bit == 1 && part == BandPart::Menu) {
            // The desktop takes the pointer for its menu.
            self.seat.buttons = 0;
            let window = self.windows.get(&number);
            let band = window.map_or(0, |window| window.band_height());
            let window = window.and_then(|window| window.toplevel());
            if let (Some(window), Some(seat)) = (window, &self.seat.seat) {
                window.show_window_menu(seat, serial, at.0 as i32, at.1 as i32 - band);
            }
            return;
        }
        if bit != 1 {
            return;
        }
        let again = self
            .seat
            .last_click
            .take()
            .is_some_and(|(window, when, where_)| {
                window == number
                    && time.wrapping_sub(when) <= DOUBLE_CLICK_MS
                    && (at.0 - where_.0).hypot(at.1 - where_.1) <= DOUBLE_CLICK_REACH
            });
        if part == BandPart::Drag {
            if again {
                self.toggle_maximized(number);
                return;
            }
            self.seat.last_click = Some((number, time, at));
        }
        self.seat.band_press = Some(BandPress {
            window: number,
            part,
            at,
            serial,
        });
        self.hover_band(number, Some(part));
    }

    /// A finger or a pen on a title bar takes the window at once: it hovers over nothing first.
    pub(super) fn band_touched(&mut self, number: u32, serial: u32, time: u32, at: (f64, f64)) {
        match self.band_under(number, at) {
            Some(BandPart::Drag) => {
                self.band_pressed(number, serial, time, 1, at);
                if self.seat.band_press.take().is_some() {
                    self.move_window(number, serial);
                }
            }
            Some(_) => {
                self.band_pressed(number, serial, time, 1, at);
                self.band_released(number, at);
                self.hover_band(number, None);
            }
            None => {}
        }
    }

    fn band_released(&mut self, number: u32, at: (f64, f64)) {
        let Some(press) = self.seat.band_press.take() else {
            return;
        };
        let part = self.band_under(number, at);
        self.hover_band(number, part);
        if press.window != number || part != Some(press.part) {
            return;
        }
        let BandPart::Button(button) = press.part else {
            return;
        };
        match button {
            CaptionButton::Maximize => self.toggle_maximized(number),
            CaptionButton::Minimize => {
                if let Some(window) = self.windows.get(&number).and_then(|w| w.toplevel()) {
                    window.set_minimized();
                }
            }
            CaptionButton::Close => {
                if let Some(window) = self.windows.get(&number) {
                    let close = control::CloseTask { task_id: window.id };
                    self.tell(window.guest, Body::CloseWindow(close));
                }
            }
        }
    }

    fn toggle_maximized(&self, number: u32) {
        let Some(window) = self.windows.get(&number).filter(|w| w.can_maximize()) else {
            return;
        };
        if let Some(toplevel) = window.toplevel() {
            if window.shape.maximized {
                toplevel.unset_maximized();
            } else {
                toplevel.set_maximized();
            }
        }
    }

    fn pointer_left(&mut self) {
        let over = self.seat.over.take();
        self.seat.edge = None;
        self.seat.band_press = None;
        let dragging = self.clips.drags();
        let buttons = std::mem::take(&mut self.seat.buttons);
        match over {
            // The app that drags keeps its press until the drag is over.
            Some(Is::Window(_)) if dragging => {}
            Some(Is::Window(number)) => {
                if buttons != 0 {
                    // The desktop took the pointer, as for a move of the window.
                    self.mouse(number, PointerAction::Cancel);
                }
                self.mouse(number, PointerAction::HoverExit);
            }
            Some(Is::Band(number)) => self.hover_band(number, None),
            _ => {}
        }
    }

    pub(super) fn window_cursor(&mut self, number: u32, cursor: WindowCursor) {
        self.seat.cursors.insert(number, cursor);
        if self.seat.over == Some(Is::Window(number)) {
            self.show_cursor();
        }
        self.show_pen_cursor();
    }

    /// What the app of a window has for a cursor. The protocol numbers the shapes as the
    /// desktop's does.
    pub(super) fn cursor_over(&self, number: u32) -> CursorShape {
        (self.seat.cursors.get(&number)).map_or(CursorShape::Default, WindowCursor::shape)
    }

    /// The cursor an app drew, on a surface for the pointer or for the pen, and its hot point.
    pub(super) fn cursor_picture(
        &mut self,
        number: u32,
        pen: bool,
    ) -> Option<(WlSurface, i32, i32)> {
        let scale = self.windows.get(&number).map_or(120, |window| window.scale);
        let image = self.seat.cursors.get(&number)?.image.as_ref()?;
        let drawn = self.drawn(image)?;
        let (width, height) = (units(image.width, scale), units(image.height, scale));
        let (hot_x, hot_y) = (
            units(image.hot_x.max(0) as u32, scale),
            units(image.hot_y.max(0) as u32, scale),
        );
        let slot = if pen {
            &mut self.seat.pen_picture
        } else {
            &mut self.seat.picture
        };
        let picture = slot.get_or_insert_with(|| {
            let surface = (self.globals.compositor).create_surface(&self.qh, Is::Picture);
            let viewport = (self.globals.viewporter).get_viewport(&surface, &self.qh, ());
            Picture { surface, viewport }
        });
        (picture.viewport).set_destination(width.max(1), height.max(1));
        picture.surface.attach(Some(&drawn), 0, 0);
        picture.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        picture.surface.commit();
        Some((picture.surface.clone(), hot_x, hot_y))
    }

    /// Gives the pointer the look of what it is over.
    fn show_cursor(&mut self) {
        let Some(pointer) = self.seat.pointer.clone() else {
            return;
        };
        let came = self.seat.came;
        let set = |state: &State, shape: Shape| {
            if let Some(device) = &state.seat.shape {
                device.set_shape(came, shape);
            }
        };
        if let Some(edge) = self.seat.edge {
            return set(self, edge_shape(edge));
        }
        let Some(Is::Window(number)) = self.seat.over else {
            return set(self, Shape::Default);
        };
        if self
            .seat
            .held
            .as_ref()
            .is_some_and(|held| held.window == number)
        {
            return pointer.set_cursor(came, None, 0, 0);
        }
        match self.cursor_over(number) {
            CursorShape::Hidden => pointer.set_cursor(came, None, 0, 0),
            CursorShape::Image => {
                if let Some((picture, x, y)) = self.cursor_picture(number, false) {
                    pointer.set_cursor(came, Some(&picture), x, y);
                }
            }
            shape => set(
                self,
                Shape::try_from(shape as u32).unwrap_or(Shape::Default),
            ),
        }
    }

    /// A picture of a guest's as a buffer of the desktop's.
    pub(super) fn drawn(&self, image: &CursorImage) -> Option<WlBuffer> {
        let length = image.width as usize * image.height as usize * 4;
        if image.width > 1024 || image.height > 1024 || image.rgba.len() != length {
            return None;
        }
        let mut bgra = image.rgba.to_vec();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        super::shm::picture(
            &self.globals.shm,
            &self.qh,
            (image.width, image.height),
            &bgra,
        )
        .ok()
    }

    /// The app wants the pointer held in place and only its motion, or no longer.
    pub(super) fn capture(&mut self, number: u32, captured: bool) {
        self.seat.wants_held.retain(|wants| *wants != number);
        if captured {
            self.seat.wants_held.push(number);
        }
        self.hold_pointer();
    }

    /// Holds the pointer for the window that wants it and has the keyboard, and no other.
    fn hold_pointer(&mut self) {
        let wants = (self.seat.keys_in).filter(|number| self.seat.wants_held.contains(number));
        if self.seat.held.as_ref().map(|held| held.window) == wants {
            return;
        }
        if let Some(held) = self.seat.held.take() {
            held.relative.destroy();
            held.locked.destroy();
        }
        let window = wants.and_then(|number| Some((number, self.windows.get(&number)?)));
        if let (Some((number, window)), Some(pointer), Some(constraints), Some(relatives)) = (
            window,
            &self.seat.pointer,
            &self.seat.constraints,
            &self.seat.relatives,
        ) {
            self.seat.held = Some(Held {
                window: number,
                locked: constraints.lock_pointer(
                    &window.surface,
                    pointer,
                    None,
                    Lifetime::Persistent,
                    &self.qh,
                    (),
                ),
                relative: relatives.get_relative_pointer(pointer, &self.qh, number),
            });
        }
        self.show_cursor();
    }

    fn captured(&self, number: u32, dx: f64, dy: f64, scroll: (f32, f32)) {
        let Some(window) = self.windows.get(&number) else {
            return;
        };
        let scale = f64::from(window.scale) / 120.0;
        self.tell(
            window.guest,
            Body::CapturedPointer(control::CapturedPointer {
                task_id: window.id,
                dx: (dx * scale) as f32,
                dy: (dy * scale) as f32,
                buttons: self.seat.buttons,
                scroll_x: scroll.0,
                scroll_y: scroll.1,
            }),
        );
    }

    /// Whether the pointer is held for `number`, so that its app gets motion and no place.
    fn is_held(&self, number: u32) -> bool {
        self.seat
            .held
            .as_ref()
            .is_some_and(|held| held.window == number)
    }

    fn key(&mut self, code: u32, down: bool) {
        let Some(window) = self
            .seat
            .keys_in
            .and_then(|number| self.windows.get(&number))
        else {
            return;
        };
        if down {
            if self.seat.down.contains(&code) {
                return;
            }
            self.seat.down.push(code);
        } else {
            let before = self.seat.down.len();
            self.seat.down.retain(|key| *key != code);
            // A key that went down elsewhere is not the app's.
            if self.seat.down.len() == before {
                return;
            }
        }
        self.tell(
            window.guest,
            Body::Key(KeyPressed {
                window_id: window.id,
                code,
                down,
                caps_lock: self.seat.locks & meta::CAPS_LOCK_ON != 0,
                num_lock: self.seat.locks & meta::NUM_LOCK_ON != 0,
            }),
        );
    }

    fn keys_enter(&mut self, number: u32, held: &[u8]) {
        self.seat.keys_in = Some(number);
        for key in held.chunks_exact(4) {
            let code = u32::from_ne_bytes([key[0], key[1], key[2], key[3]]);
            if MODIFIERS.contains(&code) {
                self.key(code, true);
            }
        }
        self.hold_pointer();
    }

    fn keys_leave(&mut self) {
        for code in std::mem::take(&mut self.seat.down) {
            self.seat.down.push(code);
            self.key(code, false);
        }
        self.seat.keys_in = None;
        self.hold_pointer();
    }

    /// The user's layout is another one now: the guests type with it.
    fn layout_changed(&mut self) {
        let Some(keys) = &self.seat.keys else { return };
        let (rate, delay) = self.seat.repeat;
        let layout = KeyboardLayout {
            keys: keys
                .layout_keys(self.seat.group)
                .into_iter()
                .map(|key| LayoutKey {
                    code: key.code,
                    levels: key.levels.to_vec(),
                    dead: key.dead,
                    caps: key.caps,
                })
                .collect(),
            repeat_delay_ms: delay.max(0) as u32,
            repeat_rate: rate.max(0) as u32,
            name: String::new(),
        };
        if layout.keys.is_empty() || self.seat.layout.as_ref() == Some(&layout) {
            return;
        }
        self.seat.layout = Some(layout.clone());
        for peer in self.peers.values() {
            peer.guest.tell(Body::KeyboardLayout(layout.clone()));
        }
    }

    pub(super) fn field_changed(&mut self, number: u32, editor: &control::ImeEditor) {
        let (id, editor) = match ImeEditor::from_control(editor) {
            Ok(checked) => checked,
            Err(why) => {
                eprintln!("dsl-hostd: a text field is not understood: {why}");
                return;
            }
        };
        let field = self.seat.fields.entry(number).or_insert_with(|| Field {
            input: TextInputV3::new(id),
            editor: ImeEditor::none(),
            cursor: None,
        });
        let was = std::mem::replace(&mut field.editor, editor.clone());
        field.input.describe(editor.clone());
        if self.seat.keys_in != Some(number) {
            return;
        }
        if was.kind.takes_text() != editor.kind.takes_text() || was.kind != editor.kind {
            self.start_field(number);
        } else {
            self.tell_field(number);
        }
    }

    pub(super) fn field_moved(&mut self, number: u32, cursor: control::ImeCursor) {
        let Some(field) = self.seat.fields.get_mut(&number) else {
            return;
        };
        if field.cursor == cursor.cursor {
            return;
        }
        field.cursor = cursor.cursor;
        if self.seat.keys_in == Some(number) {
            self.tell_field(number);
        }
    }

    /// Turns the input method on for the window's text field, or off when it has none.
    fn start_field(&mut self, number: u32) {
        let Some(text) = self.seat.text.clone() else {
            return;
        };
        let takes =
            (self.seat.fields.get(&number)).is_some_and(|field| field.editor.kind.takes_text());
        if takes {
            text.enable();
            self.tell_field(number);
        } else {
            text.disable();
            text.commit();
        }
    }

    /// Tells the input method what is around the cursor, and where it is.
    fn tell_field(&mut self, number: u32) {
        let scale = self.windows.get(&number).map_or(120, |window| window.scale);
        let (Some(text), Some(field)) = (&self.seat.text, self.seat.fields.get_mut(&number)) else {
            return;
        };
        if !field.editor.kind.takes_text() {
            return;
        }
        let (hint, purpose) = content_type(field.editor.kind);
        text.set_content_type(
            ContentHint::from_bits_truncate(hint),
            ContentPurpose::try_from(purpose).unwrap_or(ContentPurpose::Normal),
        );
        if let Some(around) = field.input.surrounding() {
            text.set_surrounding_text(around.text, around.cursor, around.anchor);
            text.set_text_change_cause(ChangeCause::Other);
        }
        if let Some(cursor) = field.cursor {
            let at = |pixels: i32| pixels * 120 / scale.max(1) as i32;
            text.set_cursor_rectangle(
                at(cursor.left),
                at(cursor.top),
                (at(cursor.right) - at(cursor.left)).max(1),
                (at(cursor.bottom) - at(cursor.top)).max(1),
            );
        }
        text.commit();
    }

    fn typed(&self, number: u32, events: Vec<dsx_window::ime::ImeEvent>) {
        let Some(window) = self.windows.get(&number) else {
            return;
        };
        for event in events {
            let body = match event.to_control() {
                control::envelope::Body::ImeComposition(what) => Body::ImeComposition(what),
                control::envelope::Body::ImeCommit(what) => Body::ImeCommit(what),
                control::envelope::Body::ImeDeleteSurrounding(what) => {
                    Body::ImeDeleteSurrounding(what)
                }
                _ => continue,
            };
            self.tell(window.guest, body);
        }
    }

    /// The window goes, and what the user was doing in it with it.
    pub(super) fn seat_window_gone(&mut self, number: u32) {
        let seat = &mut self.seat;
        seat.wants_held.retain(|wants| *wants != number);
        seat.cursors.remove(&number);
        seat.fields.remove(&number);
        seat.fingers.retain(|_, (window, _)| *window != number);
        if matches!(seat.over, Some(Is::Window(over) | Is::Band(over)) if over == number) {
            seat.over = None;
            seat.edge = None;
            seat.buttons = 0;
        }
        if seat
            .band_press
            .as_ref()
            .is_some_and(|press| press.window == number)
        {
            seat.band_press = None;
        }
        if seat.pressed_in == Some(number) {
            seat.pressed_in = None;
        }
        if seat.keys_in == Some(number) {
            seat.keys_in = None;
            seat.down.clear();
        }
        self.hold_pointer();
    }

    fn finger(&self, number: u32, id: i32, at: (f64, f64), action: PointerAction) {
        let Some((x, y)) = self.point(number, at) else {
            return;
        };
        let down = matches!(action, PointerAction::Down | PointerAction::Move);
        let event = control::PointerEvent {
            action: action as i32,
            pointer_id: id.max(0) as u32,
            x,
            y,
            buttons: u32::from(down),
            pressure: if down { 1.0 } else { 0.0 },
            ..Default::default()
        };
        self.tell_pointer(number, PointerTool::Touch, event);
    }
}

pub(super) fn what_is(surface: &WlSurface) -> Option<Is> {
    surface.data::<Is>().copied()
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        else {
            return;
        };
        use wl_seat::Capability;
        if !has.contains(Capability::Pointer) {
            state.pointer_left();
            if let Some(shape) = state.seat.shape.take() {
                shape.destroy();
            }
            if let Some(pointer) = state.seat.pointer.take() {
                pointer.release();
            }
        } else if state.seat.pointer.is_none() {
            let pointer = seat.get_pointer(qh, ());
            state.seat.shape =
                (state.seat.shapes.as_ref()).map(|shapes| shapes.get_pointer(&pointer, qh, ()));
            state.seat.pointer = Some(pointer);
        }
        if !has.contains(Capability::Keyboard) {
            state.keys_leave();
            if let Some(keyboard) = state.seat.keyboard.take() {
                keyboard.release();
            }
        } else if state.seat.keyboard.is_none() {
            state.seat.keyboard = Some(seat.get_keyboard(qh, ()));
        }
        if !has.contains(Capability::Touch) {
            if let Some(touch) = state.seat.touch.take() {
                touch.release();
            }
        } else if state.seat.touch.is_none() {
            state.seat.touch = Some(seat.get_touch(qh, ()));
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        pointer: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::{Axis, ButtonState, Event};
        match event {
            Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state.seat.over = what_is(&surface);
                state.seat.at = (surface_x, surface_y);
                state.seat.came = serial;
                state.seat.edge = None;
                state.show_cursor();
                state.pointer_moved();
            }
            Event::Leave { .. } => state.pointer_left(),
            Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.seat.at = (surface_x, surface_y);
                state.pointer_moved();
            }
            Event::Button {
                serial,
                time,
                button,
                state: WEnum::Value(is),
            } => {
                state.seat.serial = serial;
                let down = is == ButtonState::Pressed;
                match (state.seat.over, button_bit(button)) {
                    (Some(Is::Window(number)), Some(bit)) if state.is_held(number) => {
                        if down {
                            state.seat.press = serial;
                            state.seat.buttons |= bit;
                        } else {
                            state.seat.buttons &= !bit;
                        }
                        state.captured(number, 0.0, 0.0, (0.0, 0.0));
                    }
                    _ => state.pointer_button(serial, time, button, down),
                }
            }
            Event::Axis {
                axis: WEnum::Value(axis),
                value,
                ..
            } => {
                let across = u32::from(axis == Axis::HorizontalScroll);
                state.seat.scroll.continuous(across, value);
            }
            Event::AxisValue120 {
                axis: WEnum::Value(axis),
                value120,
            } => {
                let across = u32::from(axis == Axis::HorizontalScroll);
                state.seat.scroll.value120(across, value120);
            }
            Event::AxisDiscrete {
                axis: WEnum::Value(axis),
                discrete,
            } if pointer.version() < 8 => {
                let across = u32::from(axis == Axis::HorizontalScroll);
                state.seat.scroll.value120(across, discrete * 120);
            }
            Event::Frame => {
                let Some(notches) = state.seat.scroll.take() else {
                    return;
                };
                let Some(Is::Window(number)) = state.seat.over else {
                    return;
                };
                if state.is_held(number) {
                    return state.captured(number, 0.0, 0.0, notches);
                }
                let Some((x, y)) = state.point(number, state.seat.at) else {
                    return;
                };
                let event = control::PointerEvent {
                    action: PointerAction::Scroll as i32,
                    x,
                    y,
                    buttons: state.seat.buttons,
                    scroll_x: notches.0,
                    scroll_y: notches.1,
                    ..Default::default()
                };
                state.tell_pointer(number, PointerTool::Mouse, event);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        number: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            if state.is_held(*number) && state.seat.over == Some(Is::Window(*number)) {
                state.captured(*number, dx_unaccel, dy_unaccel, (0.0, 0.0));
            }
        }
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwpLockedPointerV1,
        _: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The keyboard's coming and going says when the pointer is held.
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_keyboard::{Event, KeyState, KeymapFormat};
        match event {
            Event::Keymap {
                format: WEnum::Value(KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                let fd: OwnedFd = fd;
                if let Some(keys) = &mut state.seat.keys {
                    keys.set_keymap(fd, size);
                }
                state.layout_changed();
            }
            Event::Enter {
                serial,
                surface,
                keys,
            } => {
                state.seat.serial = serial;
                if let Some(Is::Window(number)) = what_is(&surface) {
                    state.keys_enter(number, &keys);
                }
            }
            Event::Leave { .. } => state.keys_leave(),
            Event::Key {
                serial,
                key,
                state: WEnum::Value(is),
                ..
            } => {
                state.seat.serial = serial;
                match is {
                    KeyState::Pressed => {
                        state.seat.press = serial;
                        state.key(key, true);
                    }
                    KeyState::Released => state.key(key, false),
                    // The guest repeats a held key itself, as the layout says.
                    _ => {}
                }
            }
            Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(keys) = &mut state.seat.keys {
                    keys.modifiers(mods_depressed, mods_latched, mods_locked, group);
                    let (caps, num) = keys.lock_masks();
                    state.seat.locks = dsx_window::input::seat_keys::locks(mods_locked, caps, num);
                }
                if std::mem::replace(&mut state.seat.group, group) != group {
                    state.layout_changed();
                }
            }
            Event::RepeatInfo { rate, delay } => {
                state.seat.repeat = (rate, delay);
                state.layout_changed();
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_touch::Event;
        match event {
            Event::Down {
                serial,
                time,
                surface,
                id,
                x,
                y,
            } => {
                state.seat.serial = serial;
                state.seat.press = serial;
                match what_is(&surface) {
                    Some(Is::Window(number)) => {
                        state.seat.pressed_in = Some(number);
                        state.seat.fingers.insert(id, (number, (x, y)));
                        state.finger(number, id, (x, y), PointerAction::Down);
                    }
                    Some(Is::Band(number)) => state.band_touched(number, serial, time, (x, y)),
                    _ => {}
                }
            }
            Event::Motion { id, x, y, .. } => {
                if let Some((number, at)) = state.seat.fingers.get_mut(&id) {
                    *at = (x, y);
                    let number = *number;
                    state.finger(number, id, (x, y), PointerAction::Move);
                }
            }
            Event::Up { serial, id, .. } => {
                state.seat.serial = serial;
                if let Some((number, at)) = state.seat.fingers.remove(&id) {
                    state.finger(number, id, at, PointerAction::Up);
                }
            }
            Event::Cancel => {
                for (id, (number, at)) in std::mem::take(&mut state.seat.fingers) {
                    state.finger(number, id, at, PointerAction::Cancel);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for State {
    fn event(
        state: &mut Self,
        text: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event;
        let window = |surface: &WlSurface| match what_is(surface) {
            Some(Is::Window(number)) => Some(number),
            _ => None,
        };
        match event {
            Event::Enter { surface } => {
                if let Some(number) = window(&surface) {
                    state.start_field(number);
                }
                return;
            }
            Event::Leave { surface } => {
                text.disable();
                text.commit();
                if let Some(number) = window(&surface) {
                    let events = (state.seat.fields.get_mut(&number))
                        .map(|field| field.input.leave())
                        .unwrap_or_default();
                    state.typed(number, events);
                }
                return;
            }
            _ => {}
        }
        let Some(number) = state.seat.keys_in else {
            return;
        };
        let Some(field) = state.seat.fields.get_mut(&number) else {
            return;
        };
        match event {
            Event::PreeditString {
                text, cursor_begin, ..
            } => field.input.preedit(text, cursor_begin),
            Event::CommitString { text } => field.input.commit(text),
            Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => field.input.delete_surrounding(before_length, after_length),
            Event::Done { .. } => {
                let events = field.input.done();
                state.typed(number, events);
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WpCursorShapeManagerV1);
delegate_noop!(State: ignore WpCursorShapeDeviceV1);
delegate_noop!(State: ignore ZwpPointerConstraintsV1);
delegate_noop!(State: ignore ZwpRelativePointerManagerV1);
delegate_noop!(State: ignore ZwpTextInputManagerV3);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr5_the_desktop_knows_every_cursor_the_guests_name() {
        for shape in CursorShape::Default as u32..=CursorShape::ZoomOut as u32 {
            let ours = CursorShape::try_from(shape as i32).unwrap();
            let theirs = Shape::try_from(shape).unwrap();
            let name = |text: String| text.replace('_', "").to_lowercase();
            assert_eq!(name(format!("{ours:?}")), name(format!("{theirs:?}")));
        }
    }

    #[test]
    fn lfr5_every_button_of_a_mouse_is_told_apart() {
        let codes = [
            evdev_button::LEFT,
            evdev_button::RIGHT,
            evdev_button::MIDDLE,
            evdev_button::SIDE,
            evdev_button::EXTRA,
        ];
        assert_eq!(
            codes.map(button_bit),
            [Some(1), Some(2), Some(4), Some(8), Some(16)]
        );
    }
}
