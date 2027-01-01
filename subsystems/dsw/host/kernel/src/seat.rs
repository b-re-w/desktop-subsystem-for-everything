//! Which place of the guest's screen a press in a window of the host's is for. The guest's own system says where its windows
//! are and which is above which, and gives a press to the one that is uppermost there.
//!
//! Two windows that are side by side on the host may be one above the other there. So a press waits until the guest says
//! that its window is uppermost: the host has made that window the one the user is in, and the guest is told of that as
//! well. Nothing is waited for by time.

use std::collections::HashMap;

use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::window_call::Call;
use dsx_window::input::{PointerAction, PointerEvent};

#[derive(Debug, Clone, Copy, Default)]
struct Window {
    /// Left, top, right and bottom on the guest's screen.
    at: [i32; 4],
    is_minimized: bool,
    /// The pointer goes through it.
    lets_through: bool,
}

#[derive(Default)]
pub struct Seat {
    windows: HashMap<i32, Window>,
    /// From the front to the back.
    order: Vec<i32>,
    /// What waits for its window, from the press on. All of it is of one window.
    held: Vec<PointerEvent>,
    /// A button, a finger or the pen is down, and whatever it is down in has the pointer.
    is_down: bool,
}

/// How much waits at the most. A guest that never brings a window to the front gets nothing for it.
const MOST: usize = 1024;

impl Seat {
    /// Whether another window is above `id` where `event` is.
    fn is_covered(&self, id: i32, at: (f32, f32)) -> bool {
        let above = self.order.iter().take_while(|one| **one != id);
        let has = |window: &Window| {
            let [left, top, right, bottom] = window.at.map(|side| side as f32);
            (left..right).contains(&at.0) && (top..bottom).contains(&at.1)
        };
        above
            .filter_map(|one| self.windows.get(one))
            .any(|one| !one.is_minimized && !one.lets_through && has(one))
    }

    /// `event` with its place on the screen. `None` for a window that is gone.
    fn placed(&self, mut event: PointerEvent) -> Option<PointerEvent> {
        let window = self.windows.get(&event.task_id)?;
        event.x += window.at[0] as f32;
        event.y += window.at[1] as f32;
        Some(event)
    }

    /// The user did `event` in a window, whose place is from the corner of that window. What of it the guest gets now, in
    /// places of its screen.
    pub fn pointer(&mut self, event: PointerEvent) -> Vec<PointerEvent> {
        if event.action == PointerAction::Cancel && !self.held.is_empty() {
            // The guest heard of no press.
            self.held.clear();
            return Vec::new();
        }
        if !self.held.is_empty() {
            if self.held.len() < MOST {
                self.held.push(event);
            }
            return Vec::new();
        }
        let Some(now) = self.placed(event) else {
            return Vec::new();
        };
        let begins = event.action == PointerAction::Down;
        if !self.is_down && self.is_covered(event.task_id, (now.x, now.y)) {
            if begins {
                self.held.push(event);
            }
            // Nobody in the guest would know whose the pointer is that only moves there.
            return Vec::new();
        }
        self.follow(&event);
        vec![now]
    }

    fn follow(&mut self, event: &PointerEvent) {
        match event.action {
            PointerAction::Down => self.is_down = true,
            PointerAction::Up | PointerAction::Cancel => self.is_down = event.buttons != 0,
            _ => {}
        }
    }

    /// The guest says `body` of its windows. What waited for that and goes now.
    pub fn hear(&mut self, body: &Body) -> Vec<PointerEvent> {
        match body {
            Body::WindowUpdated(told) => {
                let Some(window) = &told.window else {
                    return Vec::new();
                };
                let at = window.bounds.unwrap_or_default();
                let kept = self.windows.entry(window.task_id).or_default();
                kept.at = [at.left, at.top, at.right, at.bottom];
                kept.lets_through = told.popup.as_ref().is_some_and(|it| !it.touchable);
            }
            Body::WindowRemoved(gone) => {
                self.windows.remove(&gone.task_id);
                self.order.retain(|one| *one != gone.task_id);
                self.held.retain(|event| event.task_id != gone.task_id);
            }
            Body::WindowOrder(order) => self.order.clone_from(&order.window_ids),
            Body::WindowCall(asked) => {
                if let (Some(Call::Minimize(is)), Some(window)) =
                    (asked.call, self.windows.get_mut(&asked.window_id))
                {
                    window.is_minimized = is;
                }
            }
            _ => return Vec::new(),
        }
        let first = self.held.first().and_then(|first| self.placed(*first));
        if first.is_none_or(|first| self.is_covered(first.task_id, (first.x, first.y))) {
            return Vec::new();
        }
        let held = std::mem::take(&mut self.held);
        held.into_iter()
            .filter_map(|event| {
                self.follow(&event);
                self.placed(event)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_guest_windows::types::{WindowOrder, WindowUpdated};
    use dsx_protocol::control::{Rect, TaskUpdated};
    use dsx_window::input::{buttons, PointerTool};

    fn window(task_id: i32, [left, top, right, bottom]: [i32; 4]) -> Body {
        let bounds = Some(Rect {
            left,
            top,
            right,
            bottom,
        });
        Body::WindowUpdated(WindowUpdated {
            window: Some(TaskUpdated {
                task_id,
                bounds,
                ..TaskUpdated::default()
            }),
            ..WindowUpdated::default()
        })
    }

    fn order(ids: &[i32]) -> Body {
        let window_ids = ids.to_vec();
        Body::WindowOrder(WindowOrder { window_ids })
    }

    fn does(id: i32, action: PointerAction, at: (f32, f32)) -> PointerEvent {
        let mut event = PointerEvent::new(id, action, PointerTool::Mouse, at);
        if matches!(action, PointerAction::Down | PointerAction::Move) {
            event.buttons = buttons::PRIMARY;
        }
        event
    }

    fn places(events: &[PointerEvent]) -> Vec<(f32, f32)> {
        events.iter().map(|event| (event.x, event.y)).collect()
    }

    fn seat() -> Seat {
        let mut seat = Seat::default();
        seat.hear(&window(1, [100, 50, 300, 250]));
        seat.hear(&window(2, [200, 100, 400, 300]));
        seat.hear(&order(&[1, 2]));
        seat
    }

    #[test]
    fn w_fr6_a_press_goes_where_the_window_is_on_the_guests_screen() {
        use PointerAction::{Down, HoverMove, Move, Up};
        let mut seat = seat();
        assert_eq!(
            places(&seat.pointer(does(1, HoverMove, (5.0, 6.0)))),
            [(105.0, 56.0)]
        );
        assert_eq!(
            places(&seat.pointer(does(1, Down, (150.0, 90.0)))),
            [(250.0, 140.0)]
        );
        // What is dragged goes on over any other window, and out of them all.
        assert_eq!(
            places(&seat.pointer(does(1, Move, (900.0, 0.0)))),
            [(1000.0, 50.0)]
        );
        assert_eq!(seat.pointer(does(1, Up, (0.0, 0.0))).len(), 1);
        assert_eq!(seat.pointer(does(9, Down, (0.0, 0.0))), []);
    }

    #[test]
    fn w_fr6_a_press_waits_until_its_window_is_uppermost_in_the_guest() {
        use PointerAction::{Cancel, Down, HoverMove, Up};
        let mut seat = seat();
        // Where the other one is above it, the pointer is that one's.
        assert_eq!(seat.pointer(does(2, HoverMove, (10.0, 10.0))), []);
        assert_eq!(seat.pointer(does(2, Down, (10.0, 10.0))), []);
        assert_eq!(seat.pointer(does(2, Up, (10.0, 10.0))), []);
        assert_eq!(seat.hear(&window(1, [100, 50, 300, 250])), []);
        let both = seat.hear(&order(&[2, 1]));
        assert_eq!(places(&both), [(210.0, 110.0); 2]);
        assert_eq!(both[0].action, Down);
        // One that the host took back was never there.
        assert_eq!(seat.pointer(does(1, Down, (150.0, 90.0))), []);
        assert_eq!(seat.pointer(does(1, Cancel, (150.0, 90.0))), []);
        assert_eq!(seat.hear(&order(&[1, 2])), []);
        // Beside the other one nothing is waited for.
        seat.hear(&order(&[2, 1]));
        assert_eq!(seat.pointer(does(1, Down, (10.0, 10.0))).len(), 1);
    }

    #[test]
    fn w_fr6_what_lets_the_pointer_through_or_is_not_seen_covers_nothing() {
        let mut seat = seat();
        let mut tip = window(3, [0, 0, 999, 999]);
        if let Body::WindowUpdated(told) = &mut tip {
            told.popup = Some(Default::default());
        }
        seat.hear(&tip);
        seat.hear(&order(&[3, 1, 2]));
        assert_eq!(
            seat.pointer(does(1, PointerAction::Down, (1.0, 1.0))).len(),
            1
        );
        seat.pointer(does(1, PointerAction::Up, (1.0, 1.0)));
        let call = Some(Call::Minimize(true));
        seat.hear(&Body::WindowCall(dsx_guest_windows::types::WindowCall {
            window_id: 1,
            call,
        }));
        let down = does(2, PointerAction::Down, (10.0, 10.0));
        assert_eq!(seat.pointer(down).len(), 1);
    }
}
