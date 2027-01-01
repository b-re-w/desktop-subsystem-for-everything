//! Which windows the agent tells of, and what is new of them.
//!
//! The windows are those that Windows' documentation gives a button of the taskbar, and those that belong to one of
//! these: its dialogs, menus and tips. The desktop, the taskbar and the like have none, and are not told of.

use std::collections::{HashMap, HashSet};

use dsx_guest_windows::checked::{
    FARTHEST, LONGEST_NAME, LONGEST_SIDE, LONGEST_TITLE, MOST_WINDOWS,
};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::window_call::Call;
use dsx_guest_windows::types::{Popup, WindowCall, WindowOrder, WindowUpdated};
use dsx_protocol::control::{Rect, TaskRemoved, TaskUpdated};

/// How a program knows a window.
pub type Handle = isize;

/// What Windows says of a window as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kind {
    pub style: u32,
    pub more: u32,
    /// The window that it belongs to, or 0.
    pub owner: Handle,
}

impl Kind {
    const TITLE: u32 = 0x00C0_0000;
    const TOOL: u32 = 0x0000_0080;
    const APP: u32 = 0x0004_0000;
    const NEVER_ACTIVE: u32 = 0x0800_0000;
    const LETS_THROUGH: u32 = 0x0000_0020;

    /// A program may have the user size it, and maximize it.
    const SIZES: u32 = 0x0004_0000;
    const MAXIMIZES: u32 = 0x0001_0000;

    /// Whether a visible one has a button of the taskbar.
    pub fn has_button(&self) -> bool {
        let is_kept_out = self.more & (Self::TOOL | Self::NEVER_ACTIVE) != 0;
        self.more & Self::APP != 0 || self.owner == 0 && !is_kept_out
    }
}

/// Of the windows `all` that are visible, from the front to the back, those that are told of.
pub fn told_of(all: &[(Handle, Kind)]) -> Vec<(Handle, Kind)> {
    let mut is_told: HashSet<Handle> = HashSet::new();
    loop {
        let before = is_told.len();
        // Windows keeps one behind those that belong to it, so most are found the first time.
        for (handle, kind) in all.iter().rev() {
            if kind.has_button() || is_told.contains(&kind.owner) {
                is_told.insert(*handle);
            }
        }
        if is_told.len() == before {
            break;
        }
    }
    let told = all.iter().filter(|(handle, _)| is_told.contains(handle));
    told.take(MOST_WINDOWS).copied().collect()
}

/// How a window looks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Look {
    pub kind: Kind,
    pub title: String,
    /// What program it is of, by the name that Windows has for an app of a package, or else by its file.
    pub app: String,
    pub process: u32,
    pub dpi: u32,
    /// The first point across and down and the last, as the user sees it. Of one that is minimized, where it will be.
    pub at: [i32; 4],
    /// Where the buttons of its title bar are, in the same points. Nothing for one without.
    pub buttons: Option<[i32; 4]>,
    pub is_minimized: bool,
    pub is_maximized: bool,
}

struct Window {
    id: i32,
    look: Look,
    /// What was said of it last.
    said: WindowUpdated,
    is_minimized: bool,
    is_maximized: bool,
}

/// The windows as they were told of.
#[derive(Default)]
pub struct Seen {
    last: i32,
    windows: HashMap<Handle, Window>,
    order: Vec<i32>,
    front: Handle,
}

/// The beginning of `text` that has at most so many bytes.
fn cut(text: &str, most: usize) -> String {
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// A place as it may be told. No app that asks for an odd one is to end the agent.
fn place([left, top, right, bottom]: [i32; 4]) -> Rect {
    let near = |at: i32| at.clamp(-FARTHEST, FARTHEST - LONGEST_SIDE);
    let side = |first: i32, last: i32| last.saturating_sub(first).clamp(0, LONGEST_SIDE);
    Rect {
        left: near(left),
        top: near(top),
        right: near(left) + side(left, right),
        bottom: near(top) + side(top, bottom),
    }
}

/// Where of the buttons `buttons` of a title bar the one that maximizes is, from the corner of the window at `at`: there are
/// three, and it is the middle one.
fn maximizes(buttons: [i32; 4], at: [i32; 4]) -> Option<Rect> {
    let [left, top, right, bottom] = buttons;
    let side = right.checked_sub(left)? / 3;
    let is_there = side > 0 && top < bottom && left >= at[0] && right <= at[2];
    is_there.then(|| Rect {
        left: left + side - at[0],
        top: (top - at[1]).max(0),
        right: right - side - at[0],
        bottom: bottom - at[1],
    })
}

impl Seen {
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn has(&self, handle: Handle) -> bool {
        self.windows.contains_key(&handle)
    }

    /// The window of the number `id`, and the number of the window `handle`.
    pub fn handle(&self, id: i32) -> Option<Handle> {
        let mut all = self.windows.iter();
        all.find(|(_, window)| window.id == id)
            .map(|(handle, _)| *handle)
    }

    pub fn id(&self, handle: Handle) -> Option<i32> {
        self.windows.get(&handle).map(|window| window.id)
    }

    /// The windows that are told of, with their numbers, but for those that are minimized: they have no picture.
    pub fn with_pictures(&self) -> impl Iterator<Item = (Handle, i32)> + '_ {
        let all = self.windows.iter();
        let shown = all.filter(|(_, window)| !window.look.is_minimized);
        shown.map(|(handle, window)| (*handle, window.id))
    }

    /// The windows as they are now, from the front to the back, and the one that the user is in. What of it is news.
    pub fn all(&mut self, now: Vec<(Handle, Look)>, front: Handle) -> Vec<Body> {
        let mut news = Vec::new();
        self.front = front;
        let handles: Vec<Handle> = now.iter().map(|(handle, _)| *handle).collect();
        self.windows.retain(|handle, window| {
            let stays = handles.contains(handle);
            if !stays {
                let gone = TaskRemoved { task_id: window.id };
                news.push(Body::WindowRemoved(gone));
            }
            stays
        });
        for (handle, look) in now {
            self.put(handle, look);
        }
        // From the back, so that whoever another one belongs to is mostly told of before it.
        for handle in handles.iter().rev() {
            self.say(*handle, &mut news);
        }
        let order = handles
            .iter()
            .filter_map(|it| Some(self.windows.get(it)?.id));
        let order: Vec<i32> = order.collect();
        if order != self.order {
            self.order.clone_from(&order);
            if !order.is_empty() {
                news.push(Body::WindowOrder(WindowOrder { window_ids: order }));
            }
        }
        news
    }

    /// One of the windows looks so now.
    pub fn one(&mut self, handle: Handle, look: Look) -> Vec<Body> {
        let mut news = Vec::new();
        if self.has(handle) {
            self.put(handle, look);
            self.say(handle, &mut news);
            // Where a menu is, is told by its window's place.
            let own = self.windows.iter();
            let own = own.filter(|(_, window)| window.look.kind.owner == handle);
            let own: Vec<Handle> = own.map(|(handle, _)| *handle).collect();
            for handle in own {
                self.say(handle, &mut news);
            }
        }
        news
    }

    fn put(&mut self, handle: Handle, mut look: Look) {
        if let Some(window) = self.windows.get_mut(&handle) {
            // Windows takes one that is minimized out of the way. It was where it was.
            if look.is_minimized {
                look.at = window.look.at;
            }
            window.look = look;
            return;
        }
        self.last += 1;
        let window = Window {
            id: self.last,
            look,
            said: WindowUpdated::default(),
            is_minimized: false,
            is_maximized: false,
        };
        self.windows.insert(handle, window);
    }

    fn body(&self, window: &Window) -> WindowUpdated {
        let look = &window.look;
        let owner = self.windows.get(&look.kind.owner);
        let at = place(look.at);
        let is_popup = look.kind.style & Kind::TITLE != Kind::TITLE;
        let popup = owner.filter(|_| is_popup).map(|owner| {
            let from = place(owner.look.at);
            Popup {
                left: (at.left - from.left).clamp(-FARTHEST, FARTHEST),
                top: (at.top - from.top).clamp(-FARTHEST, FARTHEST),
                touchable: look.kind.more & Kind::LETS_THROUGH == 0,
                ..Popup::default()
            }
        });
        let front = self.windows.get(&self.front);
        WindowUpdated {
            window: Some(TaskUpdated {
                task_id: window.id,
                bounds: Some(at),
                package_name: cut(&look.app, LONGEST_NAME),
                label: cut(&look.title, LONGEST_TITLE),
                focused: front.is_some_and(|front| front.id == window.id),
                density_dpi: look.dpi,
                non_resizeable: popup.is_none() && look.kind.style & Kind::SIZES == 0,
                ..TaskUpdated::default()
            }),
            parent_id: owner.map_or(0, |owner| owner.id),
            app_draws_frame: popup.is_none(),
            maximize_button: look
                .buttons
                .filter(|_| popup.is_none() && look.kind.style & Kind::MAXIMIZES != 0)
                .and_then(|buttons| maximizes(buttons, look.at)),
            popup: popup.map(Into::into),
            process_id: look.process,
        }
    }

    /// Tells of the window `handle` what is not told yet.
    fn say(&mut self, handle: Handle, news: &mut Vec<Body>) {
        let Some(window) = self.windows.get(&handle) else {
            return;
        };
        // The host has to know the one it belongs to. No window belongs to itself, so this has an end.
        let owner = window.look.kind.owner;
        if (self.windows.get(&owner)).is_some_and(|owner| owner.said.window.is_none()) {
            self.say(owner, news);
        }
        let Some(window) = self.windows.get(&handle) else {
            return;
        };
        let body = self.body(window);
        let Some(window) = self.windows.get_mut(&handle) else {
            return;
        };
        if window.said != body {
            window.said = body.clone();
            news.push(Body::WindowUpdated(body));
        }
        let window_id = window.id;
        let mut call = |call| {
            let call = Some(call);
            news.push(Body::WindowCall(WindowCall { window_id, call }));
        };
        let (is_minimized, is_maximized) = (window.look.is_minimized, window.look.is_maximized);
        // One that is minimized does not say whether it is maximized behind that.
        if !is_minimized && window.is_maximized != is_maximized {
            window.is_maximized = is_maximized;
            call(Call::Maximize(is_maximized));
        }
        if window.is_minimized != is_minimized {
            window.is_minimized = is_minimized;
            call(Call::Minimize(is_minimized));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_guest_windows::checked;

    fn kind(style: u32, more: u32, owner: Handle) -> Kind {
        Kind { style, more, owner }
    }

    const PLAIN: u32 = 0x10CF_0000;
    const MENU: u32 = 0x9600_0000;

    #[test]
    fn w_fr5_the_windows_with_a_button_of_the_taskbar_are_told_of_and_what_belongs_to_them() {
        let all = [
            (9, kind(MENU, Kind::TOOL, 8)),
            (8, kind(PLAIN, 0, 2)),
            (1, kind(MENU, Kind::TOOL, 0)),
            (2, kind(PLAIN, 0, 0)),
            (3, kind(PLAIN, Kind::APP | Kind::TOOL, 0)),
            // One of a window that nobody sees, and one of a kind that never is the active one.
            (4, kind(PLAIN, 0, 77)),
            (5, kind(PLAIN, Kind::NEVER_ACTIVE, 0)),
            (6, kind(PLAIN, Kind::APP, 77)),
        ];
        let told = told_of(&all);
        let told: Vec<_> = told.iter().map(|(handle, _)| *handle).collect();
        assert_eq!(told, [9, 8, 2, 3, 6]);
        assert_eq!(told_of(&[(1, kind(PLAIN, 0, 77))]), []);
    }

    fn look(kind: Kind, title: &str, at: [i32; 4]) -> Look {
        Look {
            kind,
            title: title.to_owned(),
            app: r"C:\Windows\notepad.exe".to_owned(),
            process: 4,
            dpi: 96,
            at,
            ..Look::default()
        }
    }

    /// What is said, with each message looked at as the host does.
    fn say(news: Vec<Body>) -> Vec<String> {
        let news = news.into_iter().map(|body| {
            checked::news(&body).unwrap();
            match body {
                Body::WindowUpdated(told) => {
                    let window = told.window.unwrap();
                    let at = window.bounds.unwrap();
                    let popup = told.popup.map(|it| format!(" by {},{}", it.left, it.top));
                    format!(
                        "{} {}{} at {},{}{} of {}",
                        window.task_id,
                        window.label,
                        if window.focused { "*" } else { "" },
                        at.left,
                        at.top,
                        popup.unwrap_or_default(),
                        told.parent_id
                    )
                }
                Body::WindowRemoved(gone) => format!("{} gone", gone.task_id),
                Body::WindowOrder(order) => format!("{:?}", order.window_ids),
                Body::WindowCall(asked) => format!("{} {:?}", asked.window_id, asked.call.unwrap()),
                other => panic!("{other:?}"),
            }
        });
        news.collect()
    }

    fn now(all: &[(Handle, &Look)]) -> Vec<(Handle, Look)> {
        let all = all.iter();
        all.map(|(handle, look)| (*handle, (*look).clone()))
            .collect()
    }

    #[test]
    fn w_fr5_only_what_changed_of_the_windows_is_said() {
        let plain = kind(PLAIN, 0, 0);
        let one = look(plain, "one", [10, 20, 110, 220]);
        let two = look(plain, "two", [0, 0, 50, 50]);
        let menu = look(kind(MENU, Kind::TOOL, 1), "menu", [15, 40, 60, 90]);
        let nothing: [&str; 0] = [];
        let mut seen = Seen::default();
        assert_eq!(say(seen.all(Vec::new(), 0)), nothing);
        assert_eq!(
            say(seen.all(now(&[(1, &one), (2, &two)]), 1)),
            ["2 two at 0,0 of 0", "1 one* at 10,20 of 0", "[1, 2]"]
        );
        assert_eq!(say(seen.all(now(&[(1, &one), (2, &two)]), 1)), nothing);
        assert_eq!(
            say(seen.all(now(&[(5, &menu), (1, &one), (2, &two)]), 1)),
            ["3 menu at 15,40 by 5,20 of 1", "[3, 1, 2]"]
        );
        // The menu's place is told by that of its window.
        let moved = look(plain, "one", [12, 20, 112, 220]);
        assert_eq!(
            say(seen.one(1, moved)),
            ["1 one* at 12,20 of 0", "3 menu at 15,40 by 3,20 of 1"]
        );
        // One that is minimized stays where it was, and comes back.
        let mut away = look(plain, "one", [-32000, -32000, -31840, -31972]);
        away.is_minimized = true;
        assert_eq!(
            say(seen.all(now(&[(2, &two), (1, &away)]), 2)),
            [
                "3 gone",
                "1 one at 12,20 of 0",
                "1 Minimize(true)",
                "2 two* at 0,0 of 0",
                "[2, 1]"
            ]
        );
        let mut large = look(plain, "one", [0, 0, 800, 600]);
        large.is_maximized = true;
        assert_eq!(
            say(seen.one(1, large)),
            ["1 one at 0,0 of 0", "1 Maximize(true)", "1 Minimize(false)"]
        );
        assert_eq!(say(seen.one(77, two.clone())), nothing);
        assert_eq!(say(seen.all(Vec::new(), 0)).len(), 2);
        assert!(seen.is_empty());
        // A window that comes again is another one.
        assert_eq!(
            say(seen.all(now(&[(2, &two)]), 0)),
            ["4 two at 0,0 of 0", "[4]"]
        );
    }

    #[test]
    fn w_fr5_a_window_says_that_its_title_bar_is_its_own_and_where_it_is_maximized() {
        let mut sized = look(kind(PLAIN, 0, 0), "one", [100, 50, 500, 400]);
        sized.buttons = Some([350, 51, 500, 81]);
        let mut fixed = sized.clone();
        fixed.kind.style &= !(Kind::SIZES | Kind::MAXIMIZES);
        let mut seen = Seen::default();
        let news = seen.all(vec![(1, sized), (2, fixed)], 0);
        let told = |id| {
            news.iter().find_map(|body| match body {
                Body::WindowUpdated(told) if told.window.as_ref()?.task_id == id => {
                    Some(told.clone())
                }
                _ => None,
            })
        };
        let (one, other) = (told(1).unwrap(), told(2).unwrap());
        assert!(one.app_draws_frame && other.app_draws_frame);
        let button = one.maximize_button.unwrap();
        assert_eq!(
            [button.left, button.top, button.right, button.bottom],
            [300, 1, 350, 31]
        );
        assert_eq!(other.maximize_button, None);
        assert!(!one.window.unwrap().non_resizeable && other.window.unwrap().non_resizeable);
    }

    #[test]
    fn w_fr5_the_window_another_one_belongs_to_is_told_of_first_wherever_it_is() {
        let plain = look(kind(PLAIN, 0, 0), "own", [0, 0, 9, 9]);
        let below = look(kind(PLAIN, 0, 1), "below", [0, 0, 9, 9]);
        let mut seen = Seen::default();
        assert_eq!(
            say(seen.all(now(&[(1, &plain), (2, &below)]), 0)),
            ["1 own at 0,0 of 0", "2 below at 0,0 of 1", "[1, 2]"]
        );
    }

    #[test]
    fn w_fr5_an_odd_window_is_told_of_as_one_that_can_be() {
        let long = "\u{AC00}".repeat(4000);
        let at = [i32::MIN, i32::MAX, i32::MAX, 0];
        let mut odd = look(kind(PLAIN, 0, 0), &long, at);
        odd.app = long;
        let mut seen = Seen::default();
        assert_eq!(say(seen.all(vec![(1, odd)], 1)).len(), 2);
    }
}
