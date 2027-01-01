//! What a window of this system is to become, by what the host says of its own window for it. The host's desktop is the one
//! that the user sees, so its windows lead, and those here follow.
//!
//! The screen here stands for whichever of the host's monitors a window is on: a window is as far from its corner as the
//! host's is from the corner of its monitor, and all of it is on the screen, or else the pointer could not get to it.

use dsx_guest_windows::types::{Monitors, WindowConfigure};
use dsx_protocol::control::Rect;

/// Left, top, right and bottom.
pub type Place = [i32; 4];

/// How a window is now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Is {
    /// As the user sees it, and with the edges that only take the pointer.
    pub seen: Place,
    pub whole: Place,
    pub is_minimized: bool,
    pub is_maximized: bool,
    pub can_be_maximized: bool,
}

/// What is done with it, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Restore,
    Maximize,
    /// Its place, with the edges.
    Put(Place),
    /// It is the one that the user is in now, or not any more.
    Front(bool),
}

fn all(rect: &Option<Rect>) -> Option<Place> {
    let rect = rect.as_ref()?;
    Some([rect.left, rect.top, rect.right, rect.bottom])
}

/// Where the host's place `at` is on a screen of `screen` points, for a window of `size`.
fn here(at: (i32, i32), size: (i32, i32), monitors: &Monitors, screen: (i32, i32)) -> (i32, i32) {
    let areas = || monitors.monitors.iter().filter_map(|one| all(&one.area));
    let has =
        |area: &Place| (area[0]..area[2]).contains(&at.0) && (area[1]..area[3]).contains(&at.1);
    // One that begins beside every monitor is on the nearest.
    let far = |area: &Place| {
        let beside = |at: i32, from: i32, to: i32| {
            i64::from((from.saturating_sub(at)).max(at.saturating_sub(to)).max(0))
        };
        beside(at.0, area[0], area[2]) + beside(at.1, area[1], area[3])
    };
    let on = areas().find(has).or_else(|| areas().min_by_key(far));
    let corner = on.map_or((0, 0), |area| (area[0], area[1]));
    let inside = |at: i32, size: i32, all: i32| at.clamp(0, all.saturating_sub(size).max(0));
    (
        inside(at.0.saturating_sub(corner.0), size.0, screen.0),
        inside(at.1.saturating_sub(corner.1), size.1, screen.1),
    )
}

/// What the host's word `now` changes in a window that is as `is`, after the word `before`. Only what the host changed is
/// done: what the window did itself, the host hears, and says again once it has done the same.
pub fn changes(
    before: &WindowConfigure,
    now: &WindowConfigure,
    is: &Is,
    monitors: &Monitors,
    screen: (i32, i32),
) -> Vec<Do> {
    let mut all = Vec::new();
    let shows_again = before.suspended && !now.suspended && is.is_minimized;
    let (was, will) = (before.maximized, now.maximized);
    let ends_maximized = was && !will && is.is_maximized;
    if shows_again || ends_maximized {
        all.push(Do::Restore);
    }
    if !was && will && !is.is_maximized && is.can_be_maximized {
        all.push(Do::Maximize);
    }
    let size = |place: &Place| (place[2] - place[0], place[3] - place[1]);
    let has_size = !now.keeps_size && now.width != 0 && now.height != 0;
    let is_moved = (before.left, before.top) != (now.left, now.top);
    // Of one that is minimized the place here is that of its button. It is put where it belongs when it shows again.
    if (has_size || is_moved || was != will) && (!is.is_minimized || shows_again) {
        let wanted = match has_size {
            true => (now.width as i32, now.height as i32),
            false => size(&is.seen),
        };
        let fills = now.maximized || now.full_screen;
        let at = match fills || is_moved || now.left != 0 || now.top != 0 {
            true => here((now.left, now.top), wanted, monitors, screen),
            // The host did not say where it is yet.
            false => (is.seen[0], is.seen[1]),
        };
        let edge = |side: usize| is.whole[side] - is.seen[side];
        let put = [
            at.0 + edge(0),
            at.1 + edge(1),
            at.0 + wanted.0 + edge(2),
            at.1 + wanted.1 + edge(3),
        ];
        if wanted.0 > 0 && wanted.1 > 0 && (put != is.whole || was != will) {
            all.push(Do::Put(put));
        }
    }
    if before.activated != now.activated {
        all.push(Do::Front(now.activated));
    }
    all
}

/// The part of the screen for windows that fill it: as large as the host's is where its main monitor is.
pub fn for_windows(monitors: &Monitors, screen: (i32, i32)) -> Option<Place> {
    let main = monitors.monitors.iter().find(|one| one.main)?;
    let (area, work) = (all(&main.area)?, all(&main.work_area)?);
    let side = |at: usize, all: i32| work[at].saturating_sub(area[at % 2]).clamp(0, all);
    let place = [
        side(0, screen.0),
        side(1, screen.1),
        side(2, screen.0),
        side(3, screen.1),
    ];
    (place[0] < place[2] && place[1] < place[3]).then_some(place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_guest_windows::types::Monitor;

    const SCREEN: (i32, i32) = (1920, 1080);

    fn rect(at: Place) -> Option<Rect> {
        let [left, top, right, bottom] = at;
        Some(Rect {
            left,
            top,
            right,
            bottom,
        })
    }

    fn monitors() -> Monitors {
        let one = |area, work, main| Monitor {
            area: rect(area),
            work_area: rect(work),
            main,
            ..Monitor::default()
        };
        Monitors {
            monitors: vec![
                one([0, 0, 1920, 1080], [0, 0, 1920, 1032], true),
                one([-1280, 0, 0, 800], [-1280, 0, 0, 760], false),
            ],
            ..Monitors::default()
        }
    }

    fn is() -> Is {
        Is {
            seen: [100, 100, 500, 400],
            whole: [93, 100, 507, 407],
            can_be_maximized: true,
            ..Is::default()
        }
    }

    fn done(before: &WindowConfigure, now: &WindowConfigure, is: &Is) -> Vec<Do> {
        changes(before, now, is, &monitors(), SCREEN)
    }

    #[test]
    fn w_fr5_a_window_here_has_the_size_and_the_place_of_the_hosts() {
        let first = WindowConfigure::default();
        // The first word leaves it as its app made it.
        assert_eq!(done(&first, &first, &is()), []);
        let moved = WindowConfigure {
            left: 300,
            top: 200,
            keeps_size: true,
            ..first
        };
        let at = [293, 200, 707, 507];
        assert_eq!(done(&first, &moved, &is()), [Do::Put(at)]);
        let sized = WindowConfigure {
            left: 300,
            top: 200,
            width: 800,
            height: 600,
            ..first
        };
        assert_eq!(
            done(&moved, &sized, &is()),
            [Do::Put([293, 200, 1107, 807])]
        );
        // On the other monitor it is as far from that one's corner, and all of it is on the screen.
        let other = WindowConfigure {
            left: -1180,
            top: 50,
            ..sized
        };
        assert_eq!(done(&sized, &other, &is()), [Do::Put([93, 50, 907, 657])]);
        let out = WindowConfigure {
            left: 1800,
            top: 1000,
            ..sized
        };
        assert_eq!(
            done(&sized, &out, &is()),
            [Do::Put([1113, 480, 1927, 1087])]
        );
    }

    #[test]
    fn w_fr5_only_what_the_host_changed_is_done() {
        let first = WindowConfigure::default();
        let full = WindowConfigure {
            maximized: true,
            width: 1920,
            height: 1032,
            activated: true,
            ..first
        };
        let now = done(&first, &full, &is());
        assert_eq!(now[..2], [Do::Maximize, Do::Put([-7, 0, 1927, 1039])]);
        assert_eq!(now.last(), Some(&Do::Front(true)));
        // The app maximized its window itself, and a word of before does not take that back.
        let own = Is {
            is_maximized: true,
            ..is()
        };
        let other = WindowConfigure {
            activated: true,
            keeps_size: true,
            ..first
        };
        assert_eq!(done(&first, &other, &own), [Do::Front(true)]);
        assert_eq!(done(&full, &first, &own)[0], Do::Restore);
        // One that the user brings back comes back, and one that an app minimized just now stays so.
        let away = Is {
            is_minimized: true,
            ..is()
        };
        let hidden = WindowConfigure {
            suspended: true,
            ..first
        };
        assert_eq!(done(&first, &first, &away), []);
        assert_eq!(done(&hidden, &first, &away), [Do::Restore]);
    }

    #[test]
    fn w_fr5_windows_fill_as_much_as_on_the_host() {
        assert_eq!(for_windows(&monitors(), SCREEN), Some([0, 0, 1920, 1032]));
        assert_eq!(for_windows(&monitors(), (800, 600)), Some([0, 0, 800, 600]));
        assert_eq!(for_windows(&Monitors::default(), SCREEN), None);
    }
}
