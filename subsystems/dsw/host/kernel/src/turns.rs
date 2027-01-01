//! What the user typed and did in the order in which they did it. Text of the input method goes to the app by way of the
//! guest's programs, and keys and the pointer go by way of its input driver, which is much faster. So once text is under
//! way, what comes behind it waits until the guest says that the app has it. Nothing is waited for by time.

use std::collections::VecDeque;

use dsx_guest_windows::types::envelope::Body;
use dsx_window::input::{InputEvent, PointerAction};

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Text(Body),
    Did(InputEvent),
}

/// The window that `body` has text for. `None` for what is no text.
pub fn of_text(body: &Body) -> Option<i32> {
    match body {
        Body::ImeComposition(told) => Some(told.task_id),
        Body::ImeCommit(told) => Some(told.task_id),
        Body::ImeDeleteSurrounding(told) => Some(told.task_id),
        _ => None,
    }
}

#[derive(Default)]
pub struct Turns {
    /// The window whose text is under way, and how much of it.
    window: i32,
    under_way: u32,
    held: VecDeque<Step>,
}

impl Turns {
    /// `step` comes for `window`. What goes on now.
    pub fn comes(&mut self, window: i32, step: Step) -> Vec<Step> {
        let mut go = Vec::new();
        if self.under_way != 0 && self.window != window {
            // The user is in another window. An app that does not take its text holds up no other.
            self.under_way = 0;
            go.extend(self.held.drain(..));
        }
        let is_text = matches!(step, Step::Text(_));
        if self.under_way != 0 && !(is_text && self.held.is_empty()) {
            self.hold(step);
            return go;
        }
        if is_text {
            self.window = window;
            self.under_way += 1;
        }
        go.push(step);
        go
    }

    fn hold(&mut self, step: Step) {
        let only_moves = |step: &Step| match step {
            Step::Did(InputEvent::Pointer(pointer)) => pointer.action == PointerAction::HoverMove,
            _ => false,
        };
        // Of a pointer that only passes, the last place is enough.
        if only_moves(&step) && self.held.back().is_some_and(only_moves) {
            self.held.pop_back();
        }
        self.held.push_back(step);
    }

    /// The app in `window` has so much of its text. What goes on with that.
    pub fn done(&mut self, window: i32, count: u32) -> Vec<Step> {
        if self.under_way == 0 || self.window != window {
            return Vec::new();
        }
        self.under_way = self.under_way.saturating_sub(count);
        let mut go = Vec::new();
        while let Some(next) = self.held.front() {
            let is_text = matches!(next, Step::Text(_));
            if self.under_way != 0 && !is_text {
                break;
            }
            self.under_way += u32::from(is_text);
            go.extend(self.held.pop_front());
        }
        go
    }

    /// The window is gone, and its text with it.
    pub fn gone(&mut self, window: i32) -> Vec<Step> {
        self.done(window, u32::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_protocol::control::ImeCommit;
    use dsx_window::input::seat_keys::SeatInput;
    use dsx_window::input::{PointerEvent, PointerTool};

    fn text(task_id: i32, text: &str) -> Step {
        let text = text.to_owned();
        Step::Text(Body::ImeCommit(ImeCommit { task_id, text }))
    }

    fn key(task_id: i32, code: u32) -> Step {
        Step::Did(InputEvent::Seat(SeatInput::Key {
            task_id,
            code,
            down: true,
            caps_lock: false,
            num_lock: false,
        }))
    }

    fn passes(x: f32) -> Step {
        let (moves, mouse) = (PointerAction::HoverMove, PointerTool::Mouse);
        Step::Did(InputEvent::Pointer(PointerEvent::new(
            1,
            moves,
            mouse,
            (x, 0.0),
        )))
    }

    #[test]
    fn w_fr6_a_key_behind_text_waits_until_the_app_has_the_text() {
        let mut turns = Turns::default();
        assert_eq!(turns.comes(1, key(1, 30)), [key(1, 30)]);
        assert_eq!(turns.comes(1, text(1, "a")), [text(1, "a")]);
        // More text goes the same way, so it is in its order by itself.
        assert_eq!(turns.comes(1, text(1, "b")), [text(1, "b")]);
        assert_eq!(turns.comes(1, key(1, 28)), []);
        assert_eq!(turns.comes(1, text(1, "c")), []);
        assert_eq!(turns.comes(1, text(1, "d")), []);
        assert_eq!(turns.comes(1, key(1, 29)), []);
        assert_eq!(turns.done(1, 1), []);
        assert_eq!(turns.done(2, 9), []);
        let next = [key(1, 28), text(1, "c"), text(1, "d")];
        assert_eq!(turns.done(1, 1), next);
        assert_eq!(turns.done(1, 2), [key(1, 29)]);
        assert_eq!(turns.comes(1, key(1, 30)), [key(1, 30)]);
    }

    #[test]
    fn w_fr6_an_app_that_takes_no_text_holds_up_no_other_window() {
        let mut turns = Turns::default();
        turns.comes(1, text(1, "a"));
        turns.comes(1, key(1, 28));
        assert_eq!(turns.comes(2, key(2, 30)), [key(1, 28), key(2, 30)]);
        turns.comes(1, text(1, "a"));
        turns.comes(1, passes(1.0));
        turns.comes(1, passes(2.0));
        assert_eq!(turns.gone(1), [passes(2.0)]);
        assert_eq!(turns.comes(1, key(1, 28)), [key(1, 28)]);
    }
}
