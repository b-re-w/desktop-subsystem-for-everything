//! The user's pen, in the windows and on their title bars.

use std::sync::atomic::{AtomicBool, Ordering};

use dsl_windows_protocol::types::CursorShape;
use dsx_protocol::control::{self, PointerAction, PointerTool};
use dsx_window::input::seat_pen::{Pen, PenFrame};
use dsx_window::input::{ContactPhase, PointerTool as Contact};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
    Shape, WpCursorShapeDeviceV1,
};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2::ZwpTabletManagerV2,
    zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2},
    zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2,
    zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2,
    zwp_tablet_pad_v2::{self, ZwpTabletPadV2},
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_tool_v2::{self, ZwpTabletToolV2},
    zwp_tablet_v2::ZwpTabletV2,
};

use super::seat::what_is;
use super::title_bar::BandPart;
use super::window::Is;
use super::State;

/// A tool of the user's, and what it is over.
#[derive(Default)]
pub struct Held {
    tool: Pen,
    over: Option<Is>,
    came: u32,
    /// The tool that is over it, for its cursor.
    near: Option<ZwpTabletToolV2>,
    shape: Option<WpCursorShapeDeviceV1>,
}

/// A contact of the pen as the guest's pointer event. The guest adds the window.
fn event(pen: &PenFrame, (x, y): (f32, f32)) -> control::PointerEvent {
    let touches = matches!(pen.phase, ContactPhase::Down | ContactPhase::Move);
    let action = match pen.phase {
        ContactPhase::Down => PointerAction::Down,
        ContactPhase::Move => PointerAction::Move,
        ContactPhase::Up => PointerAction::Up,
        ContactPhase::Cancel => PointerAction::Cancel,
        ContactPhase::Hover => PointerAction::HoverMove,
        ContactPhase::HoverExit => PointerAction::HoverExit,
    };
    control::PointerEvent {
        action: action as i32,
        x,
        y,
        buttons: pen.buttons,
        pressure: if touches {
            pen.pressure.unwrap_or(1.0)
        } else {
            0.0
        },
        tilt_x: pen.tilt.0,
        tilt_y: pen.tilt.1,
        ..Default::default()
    }
}

impl State {
    fn pen_frame(&mut self, time: u32) {
        let pen = self.seat.pen.tool.frame();
        let Some(over) = self.seat.pen.over else {
            return;
        };
        if pen.left {
            self.seat.pen.over = None;
        }
        let begins = pen.phase == ContactPhase::Down;
        let serial = self.seat.press;
        if begins {
            if let Some(edge) = self.edge_under(over, pen.position) {
                self.resize_window(over, serial, edge);
                return;
            }
        }
        match over {
            Is::Window(number) => {
                if begins {
                    self.seat.pressed_in = Some(number);
                }
                let Some(at) = self.point(number, pen.position) else {
                    return;
                };
                let tool = match pen.tool {
                    Contact::Eraser => PointerTool::Eraser,
                    _ => PointerTool::Pen,
                };
                self.tell_pointer(number, tool, event(&pen, at));
            }
            Is::Band(number) if pen.left => self.hover_band(number, None),
            // A pen takes the title bar as a finger does.
            Is::Band(number) if begins => self.band_touched(number, serial, time, pen.position),
            Is::Band(number) => {
                let part = self.band_under(number, pen.position);
                self.hover_band(number, part.filter(|part| *part != BandPart::Drag));
            }
            Is::Picture => {}
        }
    }

    /// Gives the pen the look the app under it asked for.
    pub(super) fn show_pen_cursor(&mut self) {
        let came = self.seat.pen.came;
        let (Some(tool), Some(over)) = (self.seat.pen.near.clone(), self.seat.pen.over) else {
            return;
        };
        let shape = match over {
            Is::Window(number) => match self.cursor_over(number) {
                CursorShape::Hidden => return tool.set_cursor(came, None, 0, 0),
                CursorShape::Image => {
                    if let Some((picture, x, y)) = self.cursor_picture(number, true) {
                        tool.set_cursor(came, Some(&picture), x, y);
                    }
                    return;
                }
                shape => Shape::try_from(shape as u32).unwrap_or(Shape::Default),
            },
            _ => Shape::Default,
        };
        if let Some(device) = &self.seat.pen.shape {
            device.set_shape(came, shape);
        }
    }
}

/// Whether a tool is an eraser, which it says once, before it is used.
#[derive(Default)]
pub struct Eraser(AtomicBool);

impl Dispatch<ZwpTabletToolV2, Eraser> for State {
    fn event(
        state: &mut Self,
        tool: &ZwpTabletToolV2,
        event: zwp_tablet_tool_v2::Event,
        eraser: &Eraser,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use zwp_tablet_tool_v2::{ButtonState, Event, Type};
        let pen = &mut state.seat.pen;
        match event {
            Event::Type {
                tool_type: WEnum::Value(kind),
            } => eraser.0.store(kind == Type::Eraser, Ordering::Relaxed),
            Event::ProximityIn {
                serial, surface, ..
            } => {
                pen.over = what_is(&surface);
                pen.came = serial;
                pen.near = Some(tool.clone());
                pen.tool.left = false;
                pen.tool.eraser = eraser.0.load(Ordering::Relaxed);
                if let Some(old) = pen.shape.take() {
                    old.destroy();
                }
                pen.shape = (state.seat.shapes.as_ref())
                    .map(|shapes| shapes.get_tablet_tool_v2(tool, qh, ()));
                state.show_pen_cursor();
            }
            Event::ProximityOut => pen.tool.left = true,
            Event::Down { serial } => {
                pen.tool.down = true;
                state.seat.serial = serial;
                state.seat.press = serial;
            }
            Event::Up => pen.tool.down = false,
            Event::Motion { x, y } => pen.tool.position = (x, y),
            Event::Pressure { pressure } => pen.tool.pressed_with(pressure),
            Event::Tilt { tilt_x, tilt_y } => pen.tool.tilt = (tilt_x as f32, tilt_y as f32),
            Event::Button {
                button,
                state: WEnum::Value(now),
                ..
            } => pen.tool.button(button, now == ButtonState::Pressed),
            Event::Frame { time } => state.pen_frame(time),
            Event::Removed => {
                if pen.near.as_ref() == Some(tool) {
                    pen.near = None;
                }
                tool.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwpTabletSeatV2,
        _: zwp_tablet_seat_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(State, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, Eraser::default()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}

impl Dispatch<ZwpTabletPadV2, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwpTabletPadV2,
        _: zwp_tablet_pad_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(State, ZwpTabletPadV2, [
        zwp_tablet_pad_v2::EVT_GROUP_OPCODE => (ZwpTabletPadGroupV2, ()),
    ]);
}

impl Dispatch<ZwpTabletPadGroupV2, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZwpTabletPadGroupV2,
        _: zwp_tablet_pad_group_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(State, ZwpTabletPadGroupV2, [
        zwp_tablet_pad_group_v2::EVT_RING_OPCODE => (ZwpTabletPadRingV2, ()),
        zwp_tablet_pad_group_v2::EVT_STRIP_OPCODE => (ZwpTabletPadStripV2, ()),
    ]);
}

delegate_noop!(State: ignore ZwpTabletV2);
delegate_noop!(State: ignore ZwpTabletPadRingV2);
delegate_noop!(State: ignore ZwpTabletPadStripV2);
delegate_noop!(State: ignore ZwpTabletManagerV2);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr5_a_pen_goes_with_its_pressure_only_while_it_touches() {
        let mut pen = Pen::default();
        pen.pressed_with(32768);
        pen.tilt = (10.0, -20.0);
        let hovers = event(&pen.frame(), (1.0, 2.0));
        assert_eq!(hovers.action, PointerAction::HoverMove as i32);
        assert_eq!(hovers.pressure, 0.0);
        pen.down = true;
        let touches = event(&pen.frame(), (1.0, 2.0));
        assert_eq!(touches.action, PointerAction::Down as i32);
        assert!((touches.pressure - 0.5).abs() < 0.01);
        assert_eq!((touches.tilt_x, touches.tilt_y), (10.0, -20.0));
    }
}
