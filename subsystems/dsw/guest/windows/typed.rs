//! Which app the text goes to that the host's input method makes, and what the host is told of the text there. In each
//! thread of an app that takes text there is a service of ours (`guest/text`). It tells of the place where the user types,
//! and comes for the text when the app can take it.

use std::collections::{BTreeMap, VecDeque};

use dswtext::words::{Change, Editor, Kind};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::TextDone;
use dsx_protocol::control::{ImeCursor, ImeEditor, Rect};

use crate::seen::Handle;

/// How a program knows the service of a thread: by its window.
pub type Service = usize;

struct Place {
    service: Service,
    editor: Editor,
    is_told: bool,
    /// As it was told of last, without where its cursor is.
    said: Option<ImeEditor>,
}

#[derive(Default)]
struct Under {
    /// What the service has not come for yet.
    waits: VecDeque<Change>,
    /// For which window each is that is not done, in their order.
    of: VecDeque<Handle>,
}

#[derive(Default)]
pub struct Typed {
    /// By the app's windows.
    places: BTreeMap<Handle, Place>,
    services: BTreeMap<Service, Under>,
    done: BTreeMap<Handle, u32>,
    has_come: bool,
}

/// The change that the host asks for. `None` for what is no text.
pub fn change(body: &Body) -> Option<(i32, Change)> {
    let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    Some(match body {
        Body::ImeComposition(told) => {
            let text = units(&told.text);
            let cursor = told.cursor.min(text.len() as u32);
            (told.task_id, Change::Composes { text, cursor })
        }
        Body::ImeCommit(told) => {
            let text = units(&told.text);
            (told.task_id, Change::Types { text })
        }
        Body::ImeDeleteSurrounding(told) => {
            let (before, after) = (told.before_length, told.after_length);
            (told.task_id, Change::Deletes { before, after })
        }
        _ => return None,
    })
}

impl Typed {
    /// Whether any app has had the service.
    pub fn has_come(&self) -> bool {
        self.has_come
    }

    /// The service tells of the place where the user types.
    pub fn is_at(&mut self, service: Service, editor: Editor) {
        self.has_come = true;
        let window = editor.window as Handle;
        let said = self.places.remove(&window).and_then(|place| place.said);
        // A thread has one place where the user types. One in another window of it is over.
        for place in self.places.values_mut() {
            if place.service == service && place.editor.kind != Kind::None {
                (place.editor.kind, place.is_told) = (Kind::None, false);
                (place.editor.text, place.editor.cursor) = (Vec::new(), None);
                (place.editor.start, place.editor.selection) = (0, (0, 0));
                place.editor.composed = (0, 0);
            }
        }
        let place = Place {
            service,
            editor,
            is_told: false,
            said,
        };
        self.places.insert(window, place);
    }

    /// Has `change` be done in the app's window `window`. The service that is to come for it, or `None` where there is none
    /// that could do it.
    pub fn put(&mut self, window: Handle, change: Change) -> Option<Service> {
        let place = self.places.get(&window)?;
        if place.editor.kind == Kind::None {
            return None;
        }
        let under = self.services.entry(place.service).or_default();
        under.waits.push_back(change);
        under.of.push_back(window);
        Some(place.service)
    }

    /// The service comes for what there is.
    pub fn come(&mut self, service: Service) -> Vec<Change> {
        let under = self.services.get_mut(&service);
        under
            .map(|under| under.waits.drain(..).collect())
            .unwrap_or_default()
    }

    /// So many of them are done.
    pub fn is_done(&mut self, service: Service, count: u32) {
        let Some(under) = self.services.get_mut(&service) else {
            return;
        };
        // Only what it came for.
        let count = (count as usize).min(under.of.len() - under.waits.len());
        for window in under.of.drain(..count) {
            *self.done.entry(window).or_default() += 1;
        }
    }

    /// Something for `window` was done without a service, or is not to be done at all.
    pub fn is_settled(&mut self, window: Handle) {
        *self.done.entry(window).or_default() += 1;
    }

    /// The service is gone. Nobody comes for what waits, and nobody is to wait for that.
    pub fn is_gone(&mut self, service: Service) {
        let under = self.services.remove(&service).unwrap_or_default();
        for window in under.of {
            self.is_settled(window);
        }
        self.places.retain(|_, place| place.service != service);
    }

    /// The services there are.
    pub fn services(&self) -> Vec<Service> {
        let mut all: Vec<Service> = self.places.values().map(|place| place.service).collect();
        all.extend(self.services.keys());
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Only these windows are there still.
    pub fn keep(&mut self, has: impl Fn(Handle) -> bool, is_there: impl Fn(Handle) -> bool) {
        // One that is not told of yet is kept as well, until it is gone.
        self.places
            .retain(|window, _| has(*window) || is_there(*window));
        self.done.retain(|window, _| has(*window));
    }

    /// What the host is to hear. `of` gives the number of a window and its corner on the screen, for one that it knows.
    pub fn news(&mut self, of: impl Fn(Handle) -> Option<(i32, (i32, i32))>) -> Vec<Body> {
        let mut news = Vec::new();
        for (window, place) in &mut self.places {
            let Some((task_id, corner)) = of(*window).filter(|_| !place.is_told) else {
                continue;
            };
            place.is_told = true;
            let it = &place.editor;
            let editor = ImeEditor {
                task_id,
                kind: it.kind as i32,
                text: String::from_utf16_lossy(&it.text),
                text_start: it.start,
                selection_start: it.selection.0,
                selection_end: it.selection.1,
                composition_start: it.composed.0,
                composition_end: it.composed.1,
            };
            if place.said.as_ref() != Some(&editor) {
                place.said = Some(editor.clone());
                news.push(Body::ImeEditor(editor));
            }
            if let Some([left, top, right, bottom]) = it.cursor {
                let across = |at: i32| at.saturating_sub(corner.0);
                let down = |at: i32| at.saturating_sub(corner.1);
                let cursor = Some(Rect {
                    left: across(left),
                    top: down(top),
                    right: across(right),
                    bottom: down(bottom),
                });
                news.push(Body::ImeCursor(ImeCursor { task_id, cursor }));
            }
        }
        // Behind what the text is now, so that whoever goes on then goes on from that.
        self.done.retain(|window, count| {
            let id = of(*window).map(|(id, _)| id);
            news.extend(id.map(|window_id| {
                let count = *count;
                Body::TextDone(TextDone { window_id, count })
            }));
            id.is_none()
        });
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(window: u32, text: &str, kind: Kind) -> Editor {
        let text: Vec<u16> = text.encode_utf16().collect();
        let end = text.len() as u32;
        Editor {
            window,
            kind,
            text,
            selection: (end, end),
            cursor: Some([110, 60, 111, 80]),
            ..Editor::default()
        }
    }

    fn types(text: &str) -> Change {
        let text = text.encode_utf16().collect();
        Change::Types { text }
    }

    fn of(window: Handle) -> Option<(i32, (i32, i32))> {
        (window < 10).then_some((window as i32 + 100, (100, 50)))
    }

    /// What is said, in few words.
    fn said(news: Vec<Body>) -> Vec<String> {
        let news = news.into_iter().map(|body| match body {
            Body::ImeEditor(it) => format!("{} has {:?} of {}", it.task_id, it.text, it.kind),
            Body::ImeCursor(it) => {
                let at = it.cursor.unwrap();
                format!("{} at {},{}", it.task_id, at.left, at.top)
            }
            Body::TextDone(it) => format!("{} did {}", it.window_id, it.count),
            other => panic!("{other:?}"),
        });
        news.collect()
    }

    #[test]
    fn w_fr6_text_goes_to_the_service_of_the_window_and_is_done_once_it_says_so() {
        let mut typed = Typed::default();
        assert_eq!(typed.put(1, types("a")), None);
        typed.is_at(77, editor(1, "", Kind::Text));
        assert_eq!(said(typed.news(of)), ["101 has \"\" of 2", "101 at 10,10"]);
        assert_eq!(typed.put(1, types("a")), Some(77));
        assert_eq!(typed.put(1, types("b")), Some(77));
        // It cannot be done with what it did not come for.
        typed.is_done(77, 1);
        assert_eq!(typed.news(of), []);
        assert_eq!(typed.come(77), [types("a"), types("b")]);
        assert_eq!(typed.come(77), []);
        typed.is_at(77, editor(1, "ab", Kind::Text));
        typed.is_done(77, 2);
        let all = ["101 has \"ab\" of 2", "101 at 10,10", "101 did 2"];
        assert_eq!(said(typed.news(of)), all);
        assert_eq!(typed.news(of), []);
        // A cursor that moved alone is no news of the text.
        let mut moved = editor(1, "ab", Kind::Text);
        moved.cursor = Some([120, 60, 121, 80]);
        typed.is_at(77, moved);
        assert_eq!(said(typed.news(of)), ["101 at 20,10"]);
    }

    #[test]
    fn w_fr6_nobody_waits_for_a_service_that_is_gone() {
        let mut typed = Typed::default();
        typed.is_at(77, editor(1, "", Kind::Text));
        typed.news(of);
        typed.put(1, types("a"));
        typed.is_gone(77);
        assert_eq!(said(typed.news(of)), ["101 did 1"]);
        assert!(typed.services().is_empty());
        typed.is_settled(1);
        assert_eq!(said(typed.news(of)), ["101 did 1"]);
    }

    #[test]
    fn w_fr6_a_place_in_another_window_ends_the_one_before_and_a_window_is_told_of_later() {
        let mut typed = Typed::default();
        typed.is_at(77, editor(1, "one", Kind::Text));
        typed.news(of);
        // A dialog that the host does not know yet.
        typed.is_at(77, editor(12, "two", Kind::Search));
        assert_eq!(said(typed.news(of)), ["101 has \"\" of 1"]);
        assert_eq!(typed.put(1, types("a")), None);
        let later = |window| (window == 12).then_some((5, (0, 0)));
        assert_eq!(
            said(typed.news(later)),
            ["5 has \"two\" of 12", "5 at 110,60"]
        );
        typed.keep(|_| false, |window| window == 12);
        assert_eq!(typed.services(), [77]);
        typed.keep(|_| false, |_| false);
        assert!(typed.services().is_empty());
    }

    #[test]
    fn w_fr6_what_the_host_says_of_text_is_a_change() {
        use dsx_protocol::control::{ImeCommit, ImeComposition};
        let composes = Body::ImeComposition(ImeComposition {
            task_id: 3,
            text: "한".to_owned(),
            cursor: 9,
        });
        let text = "한".encode_utf16().collect();
        let expected = Change::Composes { text, cursor: 1 };
        assert_eq!(change(&composes), Some((3, expected)));
        let commits = Body::ImeCommit(ImeCommit {
            task_id: 3,
            text: "a".to_owned(),
        });
        assert_eq!(change(&commits), Some((3, types("a"))));
        assert_eq!(change(&Body::Monitors(Default::default())), None);
    }
}
