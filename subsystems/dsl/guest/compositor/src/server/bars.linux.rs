//! The title bars of the windows whose apps draw none ([`crate::bar`]): when each is drawn anew, and what the
//! user does in it. A bar is the topmost layer of its window's frame, so it is never of another width than
//! what is below it.

use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dsx_base::text::Text;
use dsx_guest_windows::types::window_call::Call;
use dsx_guest_windows::types::{CursorShape, MenuPlace};
use dsx_protocol::control::{self, PointerAction, PointerTool};
use smithay::input::pointer::MotionEvent;
use smithay::reexports::calloop::channel;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::{SurfaceCachedState, XdgToplevelSurfaceData};

use super::input::{now, At};
use super::own::Own;
use super::pictures::Pictures;
use super::windows::{Role, Window};
use super::State;
use crate::bar::{self, Look, Part};
use crate::frame::Layer;
use crate::gfx::{Rect, Turn};

/// What a bar's layer is called in its window's frames, beside the surfaces of apps.
const LAYER: u32 = 0xff00_0000;
/// How far the pointer goes before a press on a bar moves the window, in units.
const SLACK: f64 = 4.0;
/// How soon a second press is a double one.
const DOUBLE: Duration = Duration::from_millis(400);

/// Where a bar's picture is for the host.
pub enum Given {
    /// The host reads it where it is.
    Read(u32),
    /// It was drawn into this image.
    Drawn(u32),
}

/// A window's bar as it was last drawn.
pub struct Bar {
    look: Look,
    picture: Arc<Own>,
    /// The image of it, once a frame had it.
    pub given: Option<Given>,
    /// The image of the one before.
    old: Option<Given>,
}

/// A press that began on a bar.
pub struct Press {
    id: i32,
    part: Part,
    from: (f64, f64),
}

#[derive(Default)]
pub struct Bars {
    /// What draws the titles. An app's toolkit brings it, so a distribution with apps has it.
    words: Option<Text>,
    dark: bool,
    asked: bool,
    /// The button under the pointer, and the window whose bar the pointer is in.
    over: Option<(i32, Part)>,
    on: Option<i32>,
    pub press: Option<Press>,
    last: Option<(i32, (f64, f64), Instant)>,
    /// The buttons that were down in the last event.
    down: u32,
}

/// Whether the user's desktop is dark.
fn is_dark() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|said| String::from_utf8_lossy(&said.stdout).contains("prefer-dark"))
}

fn title(role: &Role) -> String {
    match role {
        Role::X11(window) => window.title(),
        Role::Popup(_) => String::new(),
        Role::Toplevel(toplevel) => with_states(toplevel.wl_surface(), |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>()?;
            data.lock().ok()?.title.clone()
        })
        .unwrap_or_default(),
    }
}

/// Whether the window may have another size.
fn resizable(role: &Role) -> bool {
    let (least, most) = match role {
        Role::X11(window) => (window.min_size(), window.max_size()),
        Role::Popup(_) => return false,
        Role::Toplevel(toplevel) => with_states(toplevel.wl_surface(), |states| {
            let mut cached = states.cached_state.get::<SurfaceCachedState>();
            let now = cached.current();
            (Some(now.min_size), Some(now.max_size))
        }),
    };
    least.is_none_or(|least| least.is_empty()) || least != most
}

/// The window's bar for a frame of `size` pixels; `None` for a window that has none.
pub fn picture<'a>(
    bars: &Bars,
    id: i32,
    window: &'a mut Window,
    size: (u32, u32),
) -> Option<&'a mut Bar> {
    let units = window.bar_height();
    let high = (f64::from(units) * window.scale).round() as u32;
    if high == 0 || size.0 == 0 {
        return window.bar.as_mut().filter(|_| false);
    }
    let look = Look {
        title: title(&window.role),
        size: (size.0, high),
        scale: window.scale,
        resizable: resizable(&window.role),
        maximized: window.maximized,
        activated: window.activated,
        dark: bars.dark,
        over: bars.over.filter(|(over, _)| *over == id).map(|(_, part)| {
            let held = bars.press.as_ref().is_some_and(|press| press.part == part);
            (part, held)
        }),
        words: bars.words.is_some(),
    };
    if window.bar.as_ref().is_none_or(|bar| bar.look != look) {
        let (px, most) = look.title_fits();
        let words =
            (bars.words.as_ref()).and_then(|words| words.face_line(&look.title, px, most, true));
        match Own::new(look.size, &look.draw(words.as_ref())) {
            Ok(picture) => {
                let before = window.bar.take();
                let old = before.and_then(|bar| bar.given.or(bar.old));
                window.bar = Some(Bar {
                    look,
                    picture: Arc::new(picture),
                    given: None,
                    old,
                });
            }
            Err(why) => eprintln!("dsl-compositor: a title bar is not drawn: {why}"),
        }
    }
    window.bar.as_mut()
}

fn let_go(given: Option<Given>, pictures: &mut Pictures) {
    match given {
        Some(Given::Read(image)) => pictures.screen.own_gone(image),
        Some(Given::Drawn(image)) => pictures.drop_image(image),
        None => {}
    }
}

/// The bar above the other layers of the window `id`.
pub fn layer(bar: &mut Bar, pictures: &mut Pictures, id: i32, scale: f64) -> io::Result<Layer> {
    let size = bar.look.size;
    let is_new = bar.given.is_none();
    if is_new {
        let given = match pictures.screen.reads_own(&bar.picture) {
            Some(image) => Given::Read(image),
            None => {
                let image = pictures.screen.create(size, Some(Own::DRM))?;
                let all = Rect::sized(size.0, size.1);
                let picture = &bar.picture;
                pictures
                    .screen
                    .update(image, all, Own::DRM, &mut |put| picture.rows(all, put))?;
                Given::Drawn(image)
            }
        };
        bar.given = Some(given);
        let_go(bar.old.take(), pictures);
    }
    let image = match &bar.given {
        Some(Given::Read(image) | Given::Drawn(image)) => *image,
        None => 0,
    };
    Ok(Layer {
        surface: LAYER | id as u32 & 0x00ff_ffff,
        image,
        size,
        crop: [0.0, 0.0, size.0 as f32, size.1 as f32],
        place: [
            0.0,
            0.0,
            f64::from(size.0) / scale,
            f64::from(size.1) / scale,
        ],
        turn: Turn::None,
        opaque: true,
        // It is never a window's whole frame.
        showable: false,
        changed: is_new.then(|| Rect::sized(size.0, size.1)),
    })
}

/// The window goes, and its bar with it.
pub fn forget(window: &mut Window, pictures: &mut Pictures) {
    if let Some(bar) = window.bar.take() {
        let_go(bar.given, pictures);
        let_go(bar.old, pictures);
    }
}

impl State {
    /// Finds out how titles are drawn, aside: the first bar waits for none of it.
    pub fn ask_for_words(&mut self) {
        if std::mem::replace(&mut self.bars.asked, true) {
            return;
        }
        let (told, hears) = channel::channel();
        let hearing = self.handle.insert_source(hears, |event, _, state| {
            if let channel::Event::Msg((words, dark)) = event {
                state.bars.words = words;
                state.bars.dark = dark;
                for id in state.windows.keys().copied().collect::<Vec<_>>() {
                    state.draw_bar(id);
                }
            }
        });
        let started = std::thread::Builder::new()
            .name("title-bars".into())
            .spawn(move || {
                let words = Text::load().inspect_err(|why| {
                    eprintln!("dsl-compositor: title bars have no title: {why}")
                });
                let _ = told.send((words.ok(), is_dark()));
            });
        if hearing.is_err() || started.is_err() {
            eprintln!("dsl-compositor: title bars have no title");
        }
    }

    /// What is in the window's bar is other than before.
    pub fn draw_bar(&mut self, id: i32) {
        if (self.windows.get(&id)).is_some_and(|window| window.bar_height() > 0) {
            self.draw(id);
        }
    }

    fn bar_part(&self, (id, x, y): At) -> Option<Part> {
        let window = self.windows.get(&id).filter(|one| one.bar_height() > 0)?;
        let width = f64::from(window.frames.size?.0) / window.scale;
        let at = (x / window.scale, y / window.scale);
        bar::hit(width, resizable(&window.role), at)
    }

    fn over_button(&mut self, now: Option<(i32, Part)>) {
        let now = now.filter(|(_, part)| *part != Part::Caption);
        let before = std::mem::replace(&mut self.bars.over, now);
        if before != now {
            for (id, _) in before.into_iter().chain(now) {
                self.draw_bar(id);
            }
        }
    }

    /// The pointer, a pen or a finger is in a title bar that is drawn here, or a press that began in one goes
    /// on: no app hears of it then.
    pub fn bar_event(
        &mut self,
        event: &control::PointerEvent,
        tool: PointerTool,
        action: PointerAction,
    ) -> bool {
        let at = (event.window_id, f64::from(event.x), f64::from(event.y));
        let down = match (tool, action) {
            (_, PointerAction::HoverExit | PointerAction::Cancel | PointerAction::Unspecified) => {
                self.leave_bar();
                return false;
            }
            (PointerTool::Mouse, _) => event.buttons,
            (_, PointerAction::Down | PointerAction::Move) => 1,
            _ => 0,
        };
        let at = match &self.bars.press {
            Some(press) => self.where_pressed(at, Some(press.id)),
            // An app has the pointer until the button it was pressed with is up.
            None if self.input.buttons != 0 || self.is_touched(event.pointer_id) => return false,
            None => self.window_under(at, false),
        };
        let part = self.bar_part(at);
        if self.bars.press.is_none() && part.is_none() {
            self.leave_bar();
            return false;
        }
        let id = at.0;
        if self.bars.on.replace(id) != Some(id) {
            let pointer = self.pointer.clone();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: (at.1, at.2).into(),
                    serial: SERIAL_COUNTER.next_serial(),
                    time: now(),
                },
            );
            pointer.frame(self);
            self.input.over = Some(event.window_id);
            self.tell_cursor(CursorShape::Default, None);
        }
        let before = std::mem::replace(&mut self.bars.down, down);
        let came = |bit: u32| before & bit == 0 && down & bit != 0;
        let place = (at.1, at.2);
        if came(1) {
            self.dismiss_popups_unless(None);
            self.press_bar(id, part, place);
        } else if came(2) {
            self.dismiss_popups_unless(None);
            self.call(
                id,
                Call::Menu(MenuPlace {
                    x: at.1 as i32,
                    y: at.2 as i32,
                }),
            );
        }
        if let Some(press) = &self.bars.press {
            let scale = self.windows.get(&id).map_or(1.0, |window| window.scale);
            let far = (place.0 - press.from.0).hypot(place.1 - press.from.1) > SLACK * scale;
            if down & 1 == 0 {
                let pressed = press.part;
                self.bars.press = None;
                if part == Some(pressed) {
                    self.act(id, pressed);
                }
            } else if press.part == Part::Caption && far {
                // The host moves the window, and has the pointer from here on.
                self.release_buttons();
                self.call(id, Call::Move(true));
            }
        }
        self.over_button(part.map(|part| (id, part)));
        // A button looks another way while it is held.
        self.draw_bar(id);
        true
    }

    fn press_bar(&mut self, id: i32, part: Option<Part>, place: (f64, f64)) {
        let Some(part) = part else {
            return;
        };
        let scale = self.windows.get(&id).map_or(1.0, |window| window.scale);
        let again = part == Part::Caption
            && self.bars.last.take().is_some_and(|(before, from, since)| {
                before == id
                    && since.elapsed() < DOUBLE
                    && (place.0 - from.0).hypot(place.1 - from.1) <= SLACK * scale
            });
        if again {
            if (self.windows.get(&id)).is_some_and(|window| resizable(&window.role)) {
                self.act(id, Part::Maximize);
            }
            return;
        }
        if part == Part::Caption {
            self.bars.last = Some((id, place, Instant::now()));
        }
        self.bars.press = Some(Press {
            id,
            part,
            from: place,
        });
    }

    fn act(&mut self, id: i32, part: Part) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        match part {
            Part::Caption => {}
            Part::Minimize => self.call(id, Call::Minimize(true)),
            Part::Maximize => {
                let maximized = window.maximized;
                self.call(id, Call::Maximize(!maximized));
            }
            Part::Close => self.close(id),
        }
    }

    fn leave_bar(&mut self) {
        self.bars.on = None;
        self.bars.down = 0;
        if self.bars.press.take().is_some() || self.bars.over.is_some() {
            self.over_button(None);
        }
    }
}
