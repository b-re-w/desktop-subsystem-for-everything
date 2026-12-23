//! The host's pen, for the apps that know pens. To the others it is a pointer whose tip is the
//! first button.

use std::collections::HashSet;

use dsx_protocol::control::{self, PointerAction, PointerTool};
use smithay::backend::input::{
    ButtonState, TabletToolCapabilities, TabletToolDescriptor, TabletToolType,
};
use smithay::input::pointer::CursorImageStatus;
use smithay::input::SeatHandler;
use smithay::reexports::wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_manager_v2::{self, ZwpTabletManagerV2},
    zwp_tablet_seat_v2::ZwpTabletSeatV2,
    zwp_tablet_tool_v2::ZwpTabletToolV2,
    zwp_tablet_v2::ZwpTabletV2,
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{
    delegate_dispatch, delegate_global_dispatch, Client, DataInit, Dispatch, DisplayHandle,
    Resource,
};
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::tablet_manager::{
    TabletDescriptor, TabletHandle, TabletManagerState, TabletSeatHandler, TabletSeatTrait,
    TabletSeatUserData, TabletToolHandle, TabletToolUserData, TabletUserData,
};

use super::input::now;
use super::State;

/// The barrel's buttons, as the host's bits and as the kernel's codes.
const BARREL: [(u32, u32); 2] = [(32, 0x14b), (64, 0x14c)];

struct Tool {
    handle: TabletToolHandle,
    down: bool,
    buttons: u32,
}

/// The pen, which the apps hear of once the user has one.
#[derive(Default)]
pub struct Pen {
    tablet: Option<TabletHandle>,
    pen: Option<Tool>,
    eraser: Option<Tool>,
    /// The apps that asked for pens.
    known: HashSet<ClientId>,
}

/// The barrel's buttons that changed, and whether each is down now.
fn changed(before: u32, now: u32) -> impl Iterator<Item = (u32, bool)> {
    (BARREL.into_iter())
        .filter(move |(bit, _)| (before ^ now) & bit != 0)
        .map(move |(bit, code)| (code, now & bit != 0))
}

impl State {
    fn pen_tool(&mut self, eraser: bool) -> &mut Tool {
        let (display, seat) = (self.display.clone(), self.seat.tablet_seat());
        let known = if eraser {
            self.pen.eraser.is_some()
        } else {
            self.pen.pen.is_some()
        };
        let made = (!known).then(|| {
            let about = TabletToolDescriptor {
                tool_type: if eraser {
                    TabletToolType::Eraser
                } else {
                    TabletToolType::Pen
                },
                hardware_serial: 0,
                hardware_id_wacom: 0,
                capabilities: TabletToolCapabilities::PRESSURE | TabletToolCapabilities::TILT,
            };
            Tool {
                handle: seat.add_tool::<State>(self, &display, &about),
                down: false,
                buttons: 0,
            }
        });
        let slot = if eraser {
            &mut self.pen.eraser
        } else {
            &mut self.pen.pen
        };
        slot.get_or_insert_with(|| made.expect("made when there was none"))
    }

    fn tablet(&mut self) -> TabletHandle {
        let (display, seat) = (self.display.clone(), self.seat.tablet_seat());
        (self.pen.tablet)
            .get_or_insert_with(|| {
                let about = TabletDescriptor {
                    name: "Host pen".to_owned(),
                    usb_id: None,
                    syspath: None,
                };
                seat.add_tablet::<State>(&display, &about)
            })
            .clone()
    }

    /// The host's pen did something at a place of a window. `false` when the app under it knows
    /// no pens, and is to be told of a pointer.
    pub fn pen_event(
        &mut self,
        event: &control::PointerEvent,
        tool: PointerTool,
        action: PointerAction,
        under: super::input::Under,
    ) -> bool {
        let (focus, location) = under;
        let client = focus.as_ref().and_then(|(surface, _)| surface.client());
        let known = client.is_some_and(|client| self.pen.known.contains(&client.id()));
        let ends = matches!(action, PointerAction::HoverExit | PointerAction::Cancel);
        if !known && self.pen.pen.is_none() && self.pen.eraser.is_none() {
            return false;
        }
        let tablet = self.tablet();
        let time = now();
        let tool = self.pen_tool(tool == PointerTool::Eraser);
        if !known || ends {
            tool.handle.proximity_out(time);
            tool.down = false;
            tool.buttons = 0;
            return known;
        }
        tool.handle.pressure(f64::from(event.pressure));
        let tilt = (f64::from(event.tilt_x), f64::from(event.tilt_y));
        tool.handle.tilt(tilt);
        let serial = SERIAL_COUNTER.next_serial();
        tool.handle.motion(location, focus, &tablet, serial, time);
        let down = matches!(action, PointerAction::Down | PointerAction::Move);
        if std::mem::replace(&mut tool.down, down) != down {
            if down {
                tool.handle.tip_down(SERIAL_COUNTER.next_serial(), time);
            } else {
                tool.handle.tip_up(time);
            }
        }
        let before = std::mem::replace(&mut tool.buttons, event.buttons);
        for (code, down) in changed(before, event.buttons) {
            let state = if down {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            };
            let serial = SERIAL_COUNTER.next_serial();
            tool.handle.button(code, state, serial, time);
        }
        true
    }

    /// The host took the pen, as for a move of the window.
    pub fn pen_taken(&mut self) {
        for tool in [&mut self.pen.pen, &mut self.pen.eraser]
            .into_iter()
            .flatten()
        {
            tool.handle.proximity_out(now());
            tool.down = false;
            tool.buttons = 0;
        }
    }
}

impl TabletSeatHandler for State {
    fn tablet_tool_image(&mut self, _: &TabletToolDescriptor, image: CursorImageStatus) {
        let seat = self.seat.clone();
        self.cursor_image(&seat, image);
    }
}

impl Dispatch<ZwpTabletManagerV2, (), State> for State {
    fn request(
        state: &mut State,
        client: &Client,
        manager: &ZwpTabletManagerV2,
        request: zwp_tablet_manager_v2::Request,
        data: &(),
        display: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        if let zwp_tablet_manager_v2::Request::GetTabletSeat { .. } = &request {
            let backend = display.backend_handle();
            // Those of apps that ended.
            (state.pen.known).retain(|known| backend.get_client_data(known.clone()).is_ok());
            state.pen.known.insert(client.id());
        }
        <TabletManagerState as Dispatch<ZwpTabletManagerV2, (), State>>::request(
            state, client, manager, request, data, display, init,
        );
    }
}

delegate_global_dispatch!(State: [ZwpTabletManagerV2: ()] => TabletManagerState);
delegate_dispatch!(State: [ZwpTabletSeatV2: TabletSeatUserData] => TabletManagerState);
delegate_dispatch!(State: [ZwpTabletToolV2: TabletToolUserData] => TabletManagerState);
delegate_dispatch!(State: [ZwpTabletV2: TabletUserData] => TabletManagerState);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr5_a_pens_buttons_are_told_when_they_change() {
        assert_eq!(changed(0, 32).collect::<Vec<_>>(), [(0x14b, true)]);
        assert_eq!(
            changed(32, 64).collect::<Vec<_>>(),
            [(0x14b, false), (0x14c, true)]
        );
        // The tip and a mouse's buttons are not the barrel's.
        assert_eq!(changed(96, 97).count(), 0);
    }
}
