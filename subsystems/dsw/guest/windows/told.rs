//! The windows of all sessions as the host was told of them. An agent runs with the rights of a user, so what it says may
//! be anybody's word: each message is looked at, and is only of that agent's own windows. The host has one row of numbers
//! for all of them, and hears all again when it begins anew.

use std::collections::BTreeMap;

use dsx_guest_windows::checked::{self, MOST_WINDOWS};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::window_call::Call;
use dsx_guest_windows::types::{
    AppDescribed, LentBufferGone, WindowCall, WindowOrder, WindowUpdated,
};
use dsx_protocol::control::{RequestTaskFrame, TaskRemoved};

struct Window {
    /// Its number for the host.
    id: i32,
    /// What the host has of it, and the number of the window it belongs to, as its agent has that.
    said: WindowUpdated,
    parent: i32,
    is_minimized: bool,
    is_maximized: bool,
    /// What the host has of the text in it.
    editor: Option<Body>,
}

impl Window {
    fn calls(&self) -> impl Iterator<Item = Body> {
        let window_id = self.id;
        let calls = [
            self.is_maximized.then_some(Call::Maximize(true)),
            self.is_minimized.then_some(Call::Minimize(true)),
        ];
        let calls = calls.into_iter().flatten();
        calls.map(move |call| {
            let call = Some(call);
            Body::WindowCall(WindowCall { window_id, call })
        })
    }
}

/// One session's, by the numbers that its agent has for them.
#[derive(Default)]
struct Session {
    windows: BTreeMap<i32, Window>,
    order: Vec<i32>,
    /// The buffers that it lends, with their numbers for the host.
    images: BTreeMap<u32, u32>,
    /// What it said of the apps that have windows.
    apps: BTreeMap<String, AppDescribed>,
}

#[derive(Default)]
pub struct Told {
    last: i32,
    last_image: u32,
    sessions: BTreeMap<u32, Session>,
}

impl Told {
    /// As [`Told::hear`], for what is said of the pictures of the windows.
    fn hear_of_picture(&mut self, session: u32, body: Body) -> Result<Body, String> {
        checked::picture(&body)?;
        let of = self.sessions.entry(session).or_default();
        let none = |image: u32| format!("the buffer {image} is not lent");
        match body {
            Body::LentBuffer(mut told) => {
                if of.images.contains_key(&told.image) || of.images.len() == MOST_WINDOWS {
                    return Err(format!("the buffer {} cannot be lent", told.image));
                }
                let next = self.last_image.checked_add(1);
                self.last_image = next.ok_or("there were too many buffers")?;
                of.images.insert(told.image, self.last_image);
                // Where the agent has it is for the service alone.
                (told.image, told.address) = (self.last_image, 0);
                Ok(Body::LentBuffer(told))
            }
            Body::LentBufferGone(mut gone) => {
                let image = of.images.remove(&gone.image);
                gone.image = image.ok_or_else(|| none(gone.image))?;
                Ok(Body::LentBufferGone(gone))
            }
            Body::MemoryFrame(mut frame) => {
                let own = i32::try_from(frame.display_id).unwrap_or(0);
                let window = of.windows.get(&own);
                let window = window.ok_or_else(|| format!("there is no window {own}"))?;
                frame.display_id = window.id as u32;
                for layer in frame.layers.iter_mut().filter(|layer| layer.image != 0) {
                    let image = of.images.get(&layer.image);
                    layer.image = *image.ok_or_else(|| none(layer.image))?;
                }
                Ok(Body::MemoryFrame(frame))
            }
            _ => Err("an agent says nothing of that kind".to_owned()),
        }
    }

    /// As [`Told::hear`], for what is said of the text in the windows.
    fn hear_of_text(&mut self, session: u32, mut body: Body) -> Result<Vec<Body>, String> {
        checked::typed(&body)?;
        let of = self.sessions.entry(session).or_default();
        let id = match &mut body {
            Body::ImeEditor(told) => &mut told.task_id,
            Body::ImeCursor(told) => &mut told.task_id,
            Body::TextDone(told) => &mut told.window_id,
            _ => return Err("an agent says nothing of that kind".to_owned()),
        };
        let window = of.windows.get_mut(id);
        let window = window.ok_or_else(|| format!("there is no window {id}"))?;
        *id = window.id;
        if matches!(body, Body::ImeEditor(_)) {
            window.editor = Some(body.clone());
        }
        Ok(vec![body])
    }

    /// What the host says of a window, with the session whose agent has it, in that one's numbers. `None` for a window
    /// that is gone meanwhile, and for what no agent does anything for.
    pub fn for_agent(&self, body: Body) -> Option<(u32, Body)> {
        let own = |id: i32| {
            let mut all = self.sessions.iter().flat_map(|(session, of)| {
                let windows = of.windows.iter();
                windows.map(move |(own, window)| (*session, *own, window.id))
            });
            all.find(|(_, _, one)| *one == id)
                .map(|(session, own, _)| (session, own))
        };
        match body {
            Body::MemoryFrameTaken(mut taken) => {
                let (session, own) = own(i32::try_from(taken.display_id).ok()?)?;
                taken.display_id = own as u32;
                Some((session, Body::MemoryFrameTaken(taken)))
            }
            Body::RequestFrame(mut asked) => {
                let (session, own) = own(asked.task_id)?;
                asked.task_id = own;
                Some((session, Body::RequestFrame(asked)))
            }
            Body::WindowConfigure(mut now) => {
                let (session, own) = own(now.window_id)?;
                now.window_id = own;
                Some((session, Body::WindowConfigure(now)))
            }
            Body::ImeComposition(mut told) => {
                let (session, own) = own(told.task_id)?;
                told.task_id = own;
                Some((session, Body::ImeComposition(told)))
            }
            Body::ImeCommit(mut told) => {
                let (session, own) = own(told.task_id)?;
                told.task_id = own;
                Some((session, Body::ImeCommit(told)))
            }
            Body::ImeDeleteSurrounding(mut told) => {
                let (session, own) = own(told.task_id)?;
                told.task_id = own;
                Some((session, Body::ImeDeleteSurrounding(told)))
            }
            Body::CloseWindow(mut asked) => {
                let (session, own) = own(asked.task_id)?;
                asked.task_id = own;
                Some((session, Body::CloseWindow(asked)))
            }
            _ => None,
        }
    }

    /// Asks for the picture of every window, by the host's numbers.
    pub fn all_frames(&self) -> Vec<Body> {
        let of = self.sessions.values();
        let ids = of.flat_map(|of| of.windows.values().map(|window| window.id));
        ids.map(|task_id| Body::RequestFrame(RequestTaskFrame { task_id }))
            .collect()
    }

    /// What the agent of `session` says: what the host is to hear. An error for what cannot be, after which nothing that
    /// this agent says is to be taken.
    pub fn hear(&mut self, session: u32, body: Body) -> Result<Vec<Body>, String> {
        if matches!(
            body,
            Body::LentBuffer(_) | Body::LentBufferGone(_) | Body::MemoryFrame(_)
        ) {
            return self.hear_of_picture(session, body).map(|body| vec![body]);
        }
        if matches!(
            body,
            Body::ImeEditor(_) | Body::ImeCursor(_) | Body::TextDone(_)
        ) {
            return self.hear_of_text(session, body);
        }
        checked::news(&body)?;
        let of = self.sessions.entry(session).or_default();
        let none = |id: i32| format!("there is no window {id}");
        match body {
            Body::WindowUpdated(mut told) => {
                let window = told.window.as_mut().ok_or("a window with nothing of it")?;
                let (own, parent) = (window.task_id, told.parent_id);
                // Each belongs to one that is there, and none to itself by way of others.
                let mut above = parent;
                while above != 0 {
                    if above == own {
                        return Err(format!("the window {own} belongs to itself"));
                    }
                    above = of.windows.get(&above).ok_or_else(|| none(above))?.parent;
                }
                let known = of.windows.get(&own).map(|window| window.id);
                if known.is_none() && of.windows.len() == MOST_WINDOWS {
                    return Err("there are too many windows".to_owned());
                }
                let id = match known {
                    Some(id) => id,
                    None => {
                        // An agent that lets windows come and go for ever is to stop no other one.
                        let next = self.last.checked_add(1);
                        self.last = next.ok_or("there were too many windows")?;
                        self.last
                    }
                };
                window.task_id = id;
                told.parent_id = of.windows.get(&parent).map_or(0, |parent| parent.id);
                let kept = of.windows.entry(own).or_insert_with(|| Window {
                    id,
                    said: WindowUpdated::default(),
                    parent,
                    is_minimized: false,
                    is_maximized: false,
                    editor: None,
                });
                kept.parent = parent;
                kept.said = told.clone();
                Ok(vec![Body::WindowUpdated(told)])
            }
            Body::WindowRemoved(gone) => {
                let own = gone.task_id;
                let window = of.windows.remove(&own).ok_or_else(|| none(own))?;
                of.order.retain(|one| *one != own);
                let mut news = vec![Body::WindowRemoved(TaskRemoved { task_id: window.id })];
                for below in of.windows.values_mut().filter(|one| one.parent == own) {
                    below.parent = 0;
                    below.said.parent_id = 0;
                    below.said.popup = None;
                    news.push(Body::WindowUpdated(below.said.clone()));
                }
                Ok(news)
            }
            Body::WindowCall(asked) => {
                let own = asked.window_id;
                let window = of.windows.get_mut(&own).ok_or_else(|| none(own))?;
                match asked.call {
                    Some(Call::Maximize(is)) => window.is_maximized = is,
                    Some(Call::Minimize(is)) => window.is_minimized = is,
                    // The user began that just now.
                    Some(Call::Move(true) | Call::Resize(_)) => {}
                    _ => return Err("an agent says only how a window is".to_owned()),
                }
                Ok(vec![Body::WindowCall(WindowCall {
                    window_id: window.id,
                    call: asked.call,
                })])
            }
            Body::WindowOrder(order) => {
                let mut ids = order.window_ids.iter();
                if let Some(one) = ids.find(|one| !of.windows.contains_key(one)) {
                    return Err(none(*one));
                }
                of.order = order.window_ids;
                Ok(self.order().into_iter().collect())
            }
            Body::WindowCursor(mut look) => {
                let own = look.window_id;
                let window = of.windows.get(&own).ok_or_else(|| none(own))?;
                look.window_id = window.id;
                Ok(vec![Body::WindowCursor(look)])
            }
            Body::AppDescribed(app) => {
                if of.apps.len() == MOST_WINDOWS {
                    return Err("there are too many apps".to_owned());
                }
                of.apps.insert(app.app_id.clone(), app.clone());
                Ok(vec![Body::AppDescribed(app)])
            }
            Body::GuestSays(said) => Ok(vec![Body::GuestSays(said)]),
            _ => Err("an agent says nothing of that kind".to_owned()),
        }
    }

    /// The windows of one session behind those of another, as they are in it.
    fn order(&self) -> Option<Body> {
        let of = self.sessions.values();
        let all = of.flat_map(|of| of.order.iter().filter_map(|one| of.windows.get(one)));
        let window_ids: Vec<i32> = all.map(|window| window.id).take(MOST_WINDOWS).collect();
        (!window_ids.is_empty()).then_some(Body::WindowOrder(WindowOrder { window_ids }))
    }

    /// The agent of `session` is gone, and with it whoever would tell of its windows.
    pub fn gone(&mut self, session: u32) -> Vec<Body> {
        let of = self.sessions.remove(&session).unwrap_or_default();
        let ids = of.windows.values().map(|window| window.id);
        let windows = ids.map(|task_id| Body::WindowRemoved(TaskRemoved { task_id }));
        let images = of.images.values().map(|image| {
            Body::LentBufferGone(LentBufferGone {
                image: *image,
                ..LentBufferGone::default()
            })
        });
        windows.chain(images).collect()
    }

    /// All that the host has to hear when it knows nothing.
    pub fn all(&self) -> Vec<Body> {
        let mut all = Vec::new();
        for of in self.sessions.values() {
            all.extend(of.apps.values().cloned().map(Body::AppDescribed));
            // One that another belongs to comes before it. None belongs to itself, so each round finds some.
            let mut left: Vec<(&i32, &Window)> = of.windows.iter().collect();
            let mut done = vec![0];
            while !left.is_empty() {
                left.retain(|(own, window)| {
                    let is_next = done.contains(&window.parent);
                    if is_next {
                        done.push(**own);
                        all.push(Body::WindowUpdated(window.said.clone()));
                        all.extend(window.calls());
                        all.extend(window.editor.clone());
                    }
                    !is_next
                });
            }
        }
        all.extend(self.order());
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_guest_windows::types::{LentBuffer, MemoryFrame, MemoryFrameTaken, MemoryLayer, Popup};
    use dsx_protocol::control::{Rect, TaskUpdated};

    fn window(id: i32, parent_id: i32) -> Body {
        let is_popup = parent_id != 0;
        Body::WindowUpdated(WindowUpdated {
            window: Some(TaskUpdated {
                task_id: id,
                bounds: Some(Rect::default()),
                ..TaskUpdated::default()
            }),
            parent_id,
            popup: is_popup.then(|| Popup::default().into()),
            ..WindowUpdated::default()
        })
    }

    fn order(ids: &[i32]) -> Body {
        let window_ids = ids.to_vec();
        Body::WindowOrder(WindowOrder { window_ids })
    }

    fn call(window_id: i32, call: Call) -> Body {
        let call = Some(call);
        Body::WindowCall(WindowCall { window_id, call })
    }

    fn removed(task_id: i32) -> Body {
        Body::WindowRemoved(TaskRemoved { task_id })
    }

    #[test]
    fn w_fr5_the_windows_of_each_session_have_numbers_of_their_own_for_the_host() {
        let mut told = Told::default();
        assert_eq!(told.hear(1, window(1, 0)), Ok(vec![window(1, 0)]));
        assert_eq!(told.hear(2, window(1, 0)), Ok(vec![window(2, 0)]));
        assert_eq!(told.hear(2, window(5, 1)), Ok(vec![window(3, 2)]));
        assert_eq!(told.hear(1, order(&[1])), Ok(vec![order(&[1])]));
        assert_eq!(told.hear(2, order(&[5, 1])), Ok(vec![order(&[1, 3, 2])]));
        let is = || Call::Minimize(true);
        assert_eq!(told.hear(2, call(1, is())), Ok(vec![call(2, is())]));
        // A host that begins anew hears of all as it is.
        let all = [
            window(1, 0),
            window(2, 0),
            call(2, is()),
            window(3, 2),
            order(&[1, 3, 2]),
        ];
        assert_eq!(told.all(), all);
        // What belonged to one that is gone is alone, and still there.
        assert_eq!(told.hear(2, removed(1)), Ok(vec![removed(2), window(3, 0)]));
        assert_eq!(told.gone(1), [removed(1)]);
        assert_eq!(told.gone(1), []);
        assert_eq!(told.all(), [window(3, 0), order(&[3])]);
    }

    #[test]
    fn w_fr5_an_agent_cannot_say_what_is_not_or_is_not_its_own() {
        let mut told = Told::default();
        told.hear(1, window(1, 0)).unwrap();
        told.hear(2, window(1, 0)).unwrap();
        told.hear(2, window(2, 1)).unwrap();
        let before = told.all();
        for wrong in [
            window(3, 9),
            window(1, 2),
            removed(9),
            call(9, Call::Maximize(true)),
            call(1, Call::Activate(true)),
            order(&[1, 9]),
            order(&[1, 1]),
            Body::Hello(Default::default()),
            Body::WindowUpdated(WindowUpdated::default()),
        ] {
            assert!(told.hear(2, wrong.clone()).is_err(), "{wrong:?}");
        }
        assert_eq!(told.all(), before);
        // Not more than the host takes.
        for id in 3..=MOST_WINDOWS as i32 {
            told.hear(2, window(id, 0)).unwrap();
        }
        assert!(told.hear(2, window(9999, 0)).is_err());
        told.last = i32::MAX;
        assert!(told.hear(1, window(2, 0)).is_err());
    }

    #[test]
    fn w_fr6_text_goes_to_the_window_it_is_for_and_what_is_there_comes_back() {
        use dsx_guest_windows::types::TextDone;
        use dsx_protocol::control::{ImeCommit, ImeEditor};
        let mut told = Told::default();
        told.hear(1, window(1, 0)).unwrap();
        told.hear(2, window(1, 0)).unwrap();
        let types = |task_id| {
            let text = "한".to_owned();
            Body::ImeCommit(ImeCommit { task_id, text })
        };
        assert_eq!(told.for_agent(types(2)), Some((2, types(1))));
        assert_eq!(told.for_agent(types(9)), None);
        let has = |task_id| {
            Body::ImeEditor(ImeEditor {
                task_id,
                kind: 2,
                ..ImeEditor::default()
            })
        };
        assert_eq!(told.hear(2, has(1)), Ok(vec![has(2)]));
        let done = |window_id| {
            Body::TextDone(TextDone {
                window_id,
                count: 1,
            })
        };
        assert_eq!(told.hear(2, done(1)), Ok(vec![done(2)]));
        assert!(told.hear(2, done(5)).is_err() && told.hear(2, has(5)).is_err());
        // A window manager that begins anew hears of the text as well.
        assert_eq!(told.all(), [window(1, 0), window(2, 0), has(2)]);
    }

    #[test]
    fn w_fr5_what_the_host_says_of_a_window_goes_to_its_session_and_an_app_is_said_again() {
        use dsx_guest_windows::types::{CursorShape, WindowConfigure, WindowCursor};
        use dsx_protocol::control::CloseTask;
        let mut told = Told::default();
        told.hear(1, window(1, 0)).unwrap();
        told.hear(2, window(1, 0)).unwrap();
        let now = |window_id| {
            Body::WindowConfigure(WindowConfigure {
                window_id,
                width: 9,
                ..WindowConfigure::default()
            })
        };
        assert_eq!(told.for_agent(now(2)), Some((2, now(1))));
        assert_eq!(told.for_agent(now(7)), None);
        let close = |task_id| Body::CloseWindow(CloseTask { task_id });
        assert_eq!(told.for_agent(close(2)), Some((2, close(1))));
        let look = |window_id| {
            Body::WindowCursor(WindowCursor {
                window_id,
                shape: CursorShape::Text.into(),
                ..WindowCursor::default()
            })
        };
        assert_eq!(told.hear(2, look(1)), Ok(vec![look(2)]));
        assert!(told.hear(2, look(9)).is_err());
        let moves = |id| call(id, Call::Move(true));
        assert_eq!(told.hear(2, moves(1)), Ok(vec![moves(2)]));
        let app = Body::AppDescribed(AppDescribed {
            app_id: "a.exe".to_owned(),
            name: "A".to_owned(),
            ..AppDescribed::default()
        });
        assert_eq!(told.hear(2, app.clone()), Ok(vec![app.clone()]));
        assert_eq!(told.all(), [window(1, 0), app, window(2, 0)]);
    }

    fn lent(image: u32, address: u64) -> Body {
        Body::LentBuffer(LentBuffer {
            image,
            address,
            length: 4096,
            stride: 40,
            width: 10,
            height: 10,
            fourcc: u32::from_le_bytes(*b"AR24"),
            ..LentBuffer::default()
        })
    }

    fn frame(display_id: u32, image: u32) -> Body {
        Body::MemoryFrame(MemoryFrame {
            display_id,
            frame: 1,
            width: 10,
            height: 10,
            layers: vec![MemoryLayer {
                image,
                place: Some(Rect::default()),
                ..MemoryLayer::default()
            }],
            ..MemoryFrame::default()
        })
    }

    #[test]
    fn w_fr5_the_pictures_of_a_sessions_windows_go_by_the_hosts_numbers_and_back() {
        let mut told = Told::default();
        told.hear(1, window(1, 0)).unwrap();
        told.hear(2, window(1, 0)).unwrap();
        // Where the agent has the memory does not go to the host.
        assert_eq!(told.hear(1, lent(1, 99)), Ok(vec![lent(1, 0)]));
        assert_eq!(told.hear(2, lent(1, 99)), Ok(vec![lent(2, 0)]));
        assert_eq!(told.hear(2, frame(1, 1)), Ok(vec![frame(2, 2)]));
        // One window, buffer or number that is not there, or is another agent's.
        for wrong in [frame(2, 1), frame(1, 2), frame(u32::MAX, 1), lent(1, 5)] {
            assert!(told.hear(2, wrong).is_err());
        }
        let taken = |display_id| {
            Body::MemoryFrameTaken(MemoryFrameTaken {
                display_id,
                frame: 1,
            })
        };
        assert_eq!(told.for_agent(taken(2)), Some((2, taken(1))));
        assert_eq!(told.for_agent(taken(9)), None);
        assert_eq!(told.for_agent(window(1, 0)), None);
        let asked = |task_id| Body::RequestFrame(RequestTaskFrame { task_id });
        assert_eq!(told.all_frames(), [asked(1), asked(2)]);
        assert_eq!(told.for_agent(asked(2)), Some((2, asked(1))));
        let gone = |image| {
            Body::LentBufferGone(LentBufferGone {
                image,
                ..LentBufferGone::default()
            })
        };
        assert_eq!(told.gone(2), [removed(2), gone(2)]);
        assert_eq!(told.hear(1, gone(1)), Ok(vec![gone(1)]));
        assert!(told.hear(1, frame(1, 1)).is_err());
        assert_eq!(told.gone(1), [removed(1)]);
    }
}
