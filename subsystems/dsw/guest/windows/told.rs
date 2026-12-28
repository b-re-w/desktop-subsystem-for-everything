//! The windows of all sessions as the host was told of them. An agent runs with the rights of a user, so what it says may
//! be anybody's word: each message is looked at, and is only of that agent's own windows. The host has one row of numbers
//! for all of them, and hears all again when it begins anew.

use std::collections::BTreeMap;

use dsx_guest_windows::checked::{self, MOST_WINDOWS};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::window_call::Call;
use dsx_guest_windows::types::{WindowCall, WindowOrder, WindowUpdated};
use dsx_protocol::control::TaskRemoved;

struct Window {
    /// Its number for the host.
    id: i32,
    /// What the host has of it, and the number of the window it belongs to, as its agent has that.
    said: WindowUpdated,
    parent: i32,
    is_minimized: bool,
    is_maximized: bool,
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
}

#[derive(Default)]
pub struct Told {
    last: i32,
    sessions: BTreeMap<u32, Session>,
}

impl Told {
    /// What the agent of `session` says: what the host is to hear. An error for what cannot be, after which nothing that
    /// this agent says is to be taken.
    pub fn hear(&mut self, session: u32, body: Body) -> Result<Vec<Body>, String> {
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
        ids.map(|task_id| Body::WindowRemoved(TaskRemoved { task_id }))
            .collect()
    }

    /// All that the host has to hear when it knows nothing.
    pub fn all(&self) -> Vec<Body> {
        let mut all = Vec::new();
        for of in self.sessions.values() {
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
    use dsx_guest_windows::types::Popup;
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
}
