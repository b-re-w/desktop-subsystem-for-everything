//! Where the picture of each of the guest's windows comes from, and which of them is under way to the window manager.
//!
//! Windows captures an app's window for the agent, which lends the picture. Of some windows it captures none: menus, lists
//! and tips are not among those that it has for that. These are on the guest's screen as they look, above everything else,
//! so their part of the screen's picture is theirs. Any other window without a picture of its own is shown in the same way,
//! as far as no other window is above it. Another app's may be beside it there, so the agent is asked each time where the
//! window is, and only what it says then is shown.
//!
//! Both are frames of one window, so they are counted here as one row, and the guest hears only of its own.

use std::collections::HashMap;

use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::window_call::Call;
use dsx_guest_windows::types::{MemoryFrame, MemoryFrameTaken, MemoryLayer};
use dsx_protocol::control::{Rect, RequestTaskFrame};

/// The number of the buffer that is the whole screen. The guest's service counts up from 1, and never comes there.
pub const SCREEN: u32 = u32::MAX;
/// What tells a part of the screen from a picture of the window's own.
const OWN: u32 = 1;
const OF_SCREEN: u32 = 2;

/// Left, top, right and bottom.
pub type Place = [i32; 4];

fn both(one: Place, other: Place) -> Option<Place> {
    let place = [
        one[0].max(other[0]),
        one[1].max(other[1]),
        one[2].min(other[2]),
        one[3].min(other[3]),
    ];
    (place[0] < place[2] && place[1] < place[3]).then_some(place)
}

fn rect([left, top, right, bottom]: Place) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

#[derive(Debug, Default)]
struct Pane {
    at: Place,
    is_popup: bool,
    is_minimized: bool,
    /// The buffer with its own picture, for one that has it.
    own_image: Option<u32>,
    /// The last frame, as it is counted for the window manager.
    last: u64,
    /// The guest's own frame that is not read yet: its number here and there.
    own: Option<(u64, u64)>,
    /// The frame of the screen that is not read yet.
    of_screen: Option<u64>,
    /// The agent was asked where the window is, and has not answered.
    is_asked: bool,
    /// What of its part of the screen is new since the last.
    new: Option<Place>,
}

pub struct Panes {
    screen: Place,
    all: HashMap<i32, Pane>,
    order: Vec<i32>,
    /// What the guest is to hear.
    tells: Vec<Body>,
}

impl Panes {
    pub fn new((width, height): (u32, u32)) -> Panes {
        Panes {
            screen: [0, 0, width as i32, height as i32],
            all: HashMap::new(),
            order: Vec::new(),
            tells: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The guest says `body` of its windows. The frames that are to be shown for it.
    pub fn hear(&mut self, body: &Body) -> Vec<Body> {
        match body {
            Body::WindowUpdated(told) => {
                let Some(window) = &told.window else {
                    return Vec::new();
                };
                let at = window.bounds.unwrap_or_default();
                let at = [at.left, at.top, at.right, at.bottom];
                let pane = self.all.entry(window.task_id).or_default();
                pane.is_popup = told.popup.is_some();
                if pane.at != at {
                    pane.at = at;
                    pane.new = Some(at);
                }
            }
            Body::WindowRemoved(gone) => {
                self.all.remove(&gone.task_id);
                self.order.retain(|one| *one != gone.task_id);
            }
            Body::WindowOrder(order) => self.order.clone_from(&order.window_ids),
            Body::WindowCall(asked) => {
                let pane = self.all.get_mut(&asked.window_id);
                if let (Some(pane), Some(Call::Minimize(is))) = (pane, asked.call) {
                    pane.is_minimized = is;
                }
            }
            _ => return Vec::new(),
        }
        self.show()
    }

    /// `new` of the screen is new.
    pub fn painted(&mut self, new: Place) -> Vec<Body> {
        for pane in self.all.values_mut() {
            if let Some(part) = both(new, pane.at) {
                let before = pane.new.unwrap_or(part);
                pane.new = Some([
                    before[0].min(part[0]),
                    before[1].min(part[1]),
                    before[2].max(part[2]),
                    before[3].max(part[3]),
                ]);
            }
        }
        self.show()
    }

    /// Whether another window hides a part of `id` from the screen. What belongs to it, such as its menus, does not: that
    /// is gone from there with them.
    fn is_hidden(&self, id: i32, at: Place) -> bool {
        let above = self.order.iter().take_while(|one| **one != id);
        let mut above = above.filter_map(|one| self.all.get(one));
        above.any(|one| !one.is_popup && !one.is_minimized && both(one.at, at).is_some())
    }

    /// What the guest is to hear now, each once.
    pub fn tells(&mut self) -> Vec<Body> {
        std::mem::take(&mut self.tells)
    }

    fn show(&mut self) -> Vec<Body> {
        let ready = self.all.iter().filter(|(id, pane)| {
            let is_wanted = pane.own_image.is_none() && !pane.is_minimized && pane.new.is_some();
            is_wanted && pane.of_screen.is_none() && !self.is_hidden(**id, pane.at)
        });
        let mut ready: Vec<i32> = ready.map(|(id, _)| *id).collect();
        ready.sort_unstable();
        let (menus, windows): (Vec<i32>, Vec<i32>) = ready
            .into_iter()
            .partition(|id| self.all.get(id).is_some_and(|pane| pane.is_popup));
        for task_id in windows {
            let pane = self.all.get_mut(&task_id);
            if pane.is_some_and(|pane| !std::mem::replace(&mut pane.is_asked, true)) {
                let asks = RequestTaskFrame { task_id };
                self.tells.push(Body::RequestFrame(asks));
            }
        }
        menus
            .into_iter()
            .filter_map(|id| self.of_screen(id))
            .collect()
    }

    /// The frame of the window `id` that is its part of the screen.
    fn of_screen(&mut self, id: i32) -> Option<Body> {
        let screen = self.screen;
        let pane = self.all.get_mut(&id)?;
        let new = pane.new.take()?;
        let at = pane.at;
        let there = both(at, screen)?;
        pane.last += 1;
        pane.of_screen = Some(pane.last);
        let here = |[left, top, right, bottom]: Place| {
            rect([left - at[0], top - at[1], right - at[0], bottom - at[1]])
        };
        // All of it is, for what was shown before was not of the screen, or there was nothing.
        let new = both(new, there).filter(|new| pane.last > 1 && *new != there);
        Some(Body::MemoryFrame(MemoryFrame {
            display_id: id as u32,
            frame: pane.last,
            width: (at[2] - at[0]) as u32,
            height: (at[3] - at[1]) as u32,
            layers: vec![MemoryLayer {
                image: SCREEN,
                left: there[0] as f32,
                top: there[1] as f32,
                right: there[2] as f32,
                bottom: there[3] as f32,
                place: Some(here(there)),
                opaque: true,
                surface: OF_SCREEN,
                changed: Some(rect(new.unwrap_or(there))),
                ..MemoryLayer::default()
            }],
            changed: new.map(here),
        }))
    }

    /// The guest has a picture of a window itself. As it goes on, or `None` for a window that is not there.
    pub fn captured(&mut self, mut frame: MemoryFrame) -> Option<Body> {
        let id = i32::try_from(frame.display_id).ok()?;
        let pane = self.all.get_mut(&id)?;
        if frame.layers.is_empty() {
            // The agent has just said where it is.
            let is_wanted = std::mem::take(&mut pane.is_asked)
                && pane.own_image.is_none()
                && !pane.is_minimized
                && pane.of_screen.is_none();
            let at = pane.at;
            if !is_wanted || self.is_hidden(id, at) {
                return None;
            }
            return self.of_screen(id);
        }
        let image = frame.layers.first().map_or(0, |layer| layer.image);
        if pane.own_image.replace(image).is_none() {
            // Nothing of what the screen showed of it holds any more.
            frame.changed = None;
        }
        pane.last += 1;
        pane.own = Some((pane.last, frame.frame));
        frame.frame = pane.last;
        for layer in &mut frame.layers {
            layer.surface = OWN;
        }
        Some(Body::MemoryFrame(frame))
    }

    /// The guest took the buffer `image` back. A window that it was the picture of is looked at on the screen again, unless
    /// another one comes.
    pub fn gone(&mut self, image: u32) {
        let mut all = self.all.values_mut();
        if let Some(pane) = all.find(|pane| pane.own_image == Some(image)) {
            (pane.own_image, pane.new) = (None, Some(pane.at));
        }
    }

    /// The window manager read this frame, and those before it. What the guest hears of it, and the frames that waited.
    pub fn taken(&mut self, taken: &MemoryFrameTaken) -> (Option<Body>, Vec<Body>) {
        let id = i32::try_from(taken.display_id).unwrap_or(0);
        let Some(pane) = self.all.get_mut(&id) else {
            return (None, Vec::new());
        };
        pane.of_screen = pane.of_screen.filter(|frame| *frame > taken.frame);
        let own = pane.own.take_if(|(here, _)| *here <= taken.frame);
        let own = own.map(|(_, frame)| {
            let display_id = taken.display_id;
            Body::MemoryFrameTaken(MemoryFrameTaken { display_id, frame })
        });
        (own, self.show())
    }

    /// The window manager wants all of a window again. The frames for that, where it has no picture of its own.
    pub fn wanted(&mut self, id: i32) -> Vec<Body> {
        if let Some(pane) = self.all.get_mut(&id) {
            (pane.new, pane.of_screen) = (Some(pane.at), None);
        }
        self.show()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_guest_windows::checked;
    use dsx_guest_windows::types::{WindowOrder, WindowUpdated};
    use dsx_protocol::control::{TaskRemoved, TaskUpdated};

    fn window(task_id: i32, at: Place, parent_id: i32) -> Body {
        Body::WindowUpdated(WindowUpdated {
            window: Some(TaskUpdated {
                task_id,
                bounds: Some(rect(at)),
                ..TaskUpdated::default()
            }),
            parent_id,
            popup: (parent_id != 0).then(Default::default),
            ..WindowUpdated::default()
        })
    }

    fn order(ids: &[i32]) -> Body {
        let window_ids = ids.to_vec();
        Body::WindowOrder(WindowOrder { window_ids })
    }

    /// Each frame: whose, its number, which buffer, and what is new of it.
    fn said(news: Vec<Body>) -> Vec<(u32, u64, u32, Option<Place>)> {
        let frames = news.into_iter().map(|body| {
            checked::picture(&body).unwrap();
            let Body::MemoryFrame(frame) = body else {
                panic!("{body:?}");
            };
            let new = frame.changed;
            let new = new.map(|new| [new.left, new.top, new.right, new.bottom]);
            (frame.display_id, frame.frame, frame.layers[0].image, new)
        });
        frames.collect()
    }

    fn own(display_id: u32, frame: u64) -> MemoryFrame {
        MemoryFrame {
            display_id,
            frame,
            width: 9,
            height: 9,
            layers: vec![MemoryLayer {
                image: 5,
                place: Some(rect([0, 0, 9, 9])),
                ..MemoryLayer::default()
            }],
            changed: Some(rect([1, 1, 2, 2])),
        }
    }

    fn taken(display_id: u32, frame: u64) -> MemoryFrameTaken {
        MemoryFrameTaken { display_id, frame }
    }

    #[test]
    fn w_fr5_a_menu_is_shown_by_its_part_of_the_screen() {
        let mut panes = Panes::new((800, 600));
        panes.hear(&window(1, [0, 0, 400, 300], 0));
        panes.captured(own(1, 1));
        let menu = panes.hear(&window(2, [50, 40, 150, 240], 1));
        let Body::MemoryFrame(frame) = &menu[0] else {
            panic!("{menu:?}");
        };
        let layer = &frame.layers[0];
        assert_eq!((frame.width, frame.height), (100, 200));
        assert_eq!(
            [layer.left, layer.top, layer.right, layer.bottom],
            [50.0, 40.0, 150.0, 240.0]
        );
        assert_eq!(layer.place, Some(rect([0, 0, 100, 200])));
        assert_eq!(said(menu), [(2, 1, SCREEN, None)]);
        // What is painted meanwhile waits, all of it, until the first is read. What is beside it is nothing of it.
        assert_eq!(said(panes.painted([60, 50, 70, 60])), []);
        assert_eq!(said(panes.painted([80, 90, 900, 95])), []);
        assert_eq!(said(panes.painted([500, 500, 510, 510])), []);
        let (guest, next) = panes.taken(&taken(2, 1));
        assert_eq!(guest, None);
        assert_eq!(said(next), [(2, 2, SCREEN, Some([10, 10, 100, 55]))]);
        assert_eq!(panes.taken(&taken(2, 2)), (None, vec![]));
        assert_eq!(said(panes.wanted(2)).len(), 1);
    }

    #[test]
    fn w_fr5_a_window_with_a_picture_of_its_own_is_not_taken_from_the_screen() {
        let mut panes = Panes::new((800, 600));
        // Until there is one, the screen's is better than none.
        assert_eq!(panes.hear(&window(1, [0, 0, 40, 30], 0)), []);
        assert_eq!(panes.tells(), [asks(1)]);
        let first = said(panes.captured(is_there(1)).into_iter().collect());
        assert_eq!(first, [(1, 1, SCREEN, None)]);
        // The first of its own is all new, and is counted on.
        let now = said(panes.captured(own(1, 1)).into_iter().collect());
        assert_eq!(now, [(1, 2, 5, None)]);
        assert_eq!(panes.painted([0, 0, 9, 9]), []);
        // The guest hears of its own by its own number, and not of the other.
        assert_eq!(panes.taken(&taken(1, 1)), (None, vec![]));
        let heard = Body::MemoryFrameTaken(taken(1, 1));
        assert_eq!(panes.taken(&taken(1, 2)), (Some(heard), vec![]));
        let now = said(panes.captured(own(1, 2)).into_iter().collect());
        assert_eq!(now, [(1, 3, 5, Some([1, 1, 2, 2]))]);
        assert_eq!(panes.captured(own(7, 1)), None);
        // When it has none any more, the screen's is all that there is.
        panes.gone(99);
        assert_eq!(panes.painted([0, 0, 9, 9]), []);
        panes.gone(5);
        panes.painted([0, 0, 9, 9]);
        assert_eq!(panes.tells(), [asks(1)]);
    }

    fn asks(task_id: i32) -> Body {
        Body::RequestFrame(RequestTaskFrame { task_id })
    }

    /// The agent's word that the window is where it said.
    fn is_there(display_id: u32) -> MemoryFrame {
        MemoryFrame {
            display_id,
            width: 9,
            height: 9,
            ..MemoryFrame::default()
        }
    }

    #[test]
    fn w_fr5_a_window_is_shown_by_the_screen_only_where_it_is_when_it_is_shown() {
        let mut panes = Panes::new((800, 600));
        panes.hear(&window(1, [0, 0, 40, 30], 0));
        assert_eq!(panes.tells(), [asks(1)]);
        // It is asked once, and what it says now holds: not where it was.
        panes.painted([0, 0, 9, 9]);
        panes.hear(&window(1, [100, 100, 140, 130], 0));
        assert_eq!(panes.tells(), []);
        let Some(Body::MemoryFrame(frame)) = panes.captured(is_there(1)) else {
            panic!("it is not shown");
        };
        assert_eq!((frame.layers[0].left, frame.layers[0].top), (100.0, 100.0));
        // While that is read, nothing more is asked. Then it is, once something was painted there.
        panes.painted([110, 110, 120, 120]);
        assert_eq!(panes.tells(), []);
        assert_eq!(panes.taken(&taken(1, 1)), (None, vec![]));
        assert_eq!(panes.tells(), [asks(1)]);
        let now = said(panes.captured(is_there(1)).into_iter().collect());
        assert_eq!(now, [(1, 2, SCREEN, Some([10, 10, 20, 20]))]);
        panes.taken(&taken(1, 2));
        // An answer that nobody waits for shows nothing, nor does one of a window that another one came above.
        assert_eq!(panes.captured(is_there(1)), None);
        panes.painted([110, 110, 120, 120]);
        assert_eq!(panes.tells(), [asks(1)]);
        panes.hear(&window(2, [90, 90, 500, 400], 0));
        panes.hear(&order(&[2, 1]));
        assert_eq!(panes.captured(is_there(1)), None);
    }

    #[test]
    fn w_fr5_what_is_behind_another_window_is_not_shown_as_that_one_looks() {
        let mut panes = Panes::new((800, 600));
        panes.hear(&window(1, [0, 0, 400, 300], 0));
        panes.hear(&window(2, [100, 100, 500, 400], 0));
        for id in [1, 2] {
            panes.captured(is_there(id));
            panes.taken(&taken(id, 1));
        }
        panes.tells();
        panes.hear(&order(&[2, 1]));
        panes.painted([100, 100, 200, 200]);
        assert_eq!(panes.tells(), [asks(2)]);
        let now = said(panes.captured(is_there(2)).into_iter().collect());
        assert_eq!(now, [(2, 2, SCREEN, Some([0, 0, 100, 100]))]);
        panes.taken(&taken(2, 2));
        // It is there again once the other one is gone.
        let gone = Body::WindowRemoved(TaskRemoved { task_id: 2 });
        panes.hear(&gone);
        assert_eq!(panes.tells(), [asks(1)]);
        // A part that is not on the screen is left out, and a window that is nowhere on it has nothing.
        assert!(panes.hear(&window(3, [790, 590, 900, 700], 1)).len() == 1);
        assert_eq!(panes.hear(&window(4, [900, 0, 950, 50], 1)), []);
    }
}
