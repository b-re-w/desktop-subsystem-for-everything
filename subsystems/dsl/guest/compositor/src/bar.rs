//! The title bar of an app that draws none. On its own desktop the window manager draws one; here this
//! program is that window manager, so the window keeps the look of its desktop on every host. It is
//! GNOME's: the title in the middle, and the buttons at the right.
//!
//! Places are in the window's units, as an app counts them, and only the picture is in pixels.

use dsx_base::text::Coverage;

/// How high the bar is: GTK's for a window that has no header of its own.
pub const HEIGHT: i32 = 37;
/// How large the title is: eleven points.
const TITLE: f64 = 11.0 * 96.0 / 72.0;
/// A button's round ground, the room between two, and the sign in it.
const BUTTON: f64 = 24.0;
const BETWEEN: f64 = 13.0;
const EDGE: f64 = 7.0;
const SIGN: f64 = 8.0;

/// What of a bar is at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// What the window is moved by.
    Caption,
    Minimize,
    Maximize,
    Close,
}

/// The buttons from the right. A window of one size is not maximized.
fn buttons(resizable: bool) -> &'static [Part] {
    if resizable {
        &[Part::Close, Part::Maximize, Part::Minimize]
    } else {
        &[Part::Close, Part::Minimize]
    }
}

/// The middle of the button that is `at` from the right, in a bar `width` wide.
fn middle(width: f64, at: usize) -> (f64, f64) {
    let right = EDGE + BUTTON / 2.0 + at as f64 * (BUTTON + BETWEEN);
    (width - right, f64::from(HEIGHT) / 2.0)
}

/// What is at (`x`, `y`) in the bar of a window `width` wide; `None` below the bar.
pub fn hit(width: f64, resizable: bool, (x, y): (f64, f64)) -> Option<Part> {
    if !(0.0..f64::from(HEIGHT)).contains(&y) || !(0.0..width).contains(&x) {
        return None;
    }
    // A button reaches half way to the next and to the edge, so that no press between two moves
    // the window, and the corner of the screen closes one that fills it.
    let button = (buttons(resizable).iter().enumerate()).find(|(at, _)| {
        let left = middle(width, *at).0 - (BUTTON + BETWEEN) / 2.0;
        x >= left
    });
    Some(button.map_or(Part::Caption, |(_, part)| *part))
}

/// Left, top, right and bottom of the maximize button, over which the host offers its layouts.
pub fn maximize(width: f64) -> [f64; 4] {
    let (x, y) = middle(width, 1);
    let (half, high) = ((BUTTON + BETWEEN) / 2.0, BUTTON / 2.0);
    [x - half, y - high, x + half, y + high]
}

/// The room the title has in a bar `width` wide: as much at both sides, so that it is in the middle.
fn title_room(width: f64, resizable: bool) -> f64 {
    let last = buttons(resizable).len() - 1;
    let side = width - middle(width, last).0 + BUTTON / 2.0 + EDGE;
    (width - 2.0 * side).max(0.0)
}

/// How a bar looks.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub title: String,
    /// The window's width and the bar's height in pixels, and the pixels of a unit.
    pub size: (u32, u32),
    pub scale: f64,
    pub resizable: bool,
    pub maximized: bool,
    pub activated: bool,
    pub dark: bool,
    /// The button under the pointer, and whether it is held down.
    pub over: Option<(Part, bool)>,
    /// The words can be drawn by now.
    pub words: bool,
}

/// Red, green and blue from 0 to 1.
type Color = [f64; 3];

fn mixed(below: Color, above: Color, share: f64) -> Color {
    std::array::from_fn(|at| below[at] + (above[at] - below[at]) * share.clamp(0.0, 1.0))
}

/// How much of a pixel a line from `a` to `b` covers, `thick` wide.
fn line((x, y): (f64, f64), a: (f64, f64), b: (f64, f64), thick: f64) -> f64 {
    let (along, from) = ((b.0 - a.0, b.1 - a.1), (x - a.0, y - a.1));
    let length = along.0 * along.0 + along.1 * along.1;
    let at = ((from.0 * along.0 + from.1 * along.1) / length.max(1e-9)).clamp(0.0, 1.0);
    let away = (from.0 - along.0 * at).hypot(from.1 - along.1 * at);
    (thick / 2.0 + 0.5 - away).clamp(0.0, 1.0)
}

/// The same of the outline of a rectangle.
fn frame(at: (f64, f64), [left, top, right, bottom]: [f64; 4], thick: f64) -> f64 {
    let corners = [(left, top), (right, top), (right, bottom), (left, bottom)];
    (0..4)
        .map(|side| line(at, corners[side], corners[(side + 1) % 4], thick))
        .fold(0.0, f64::max)
}

impl Look {
    /// What the title is drawn with: its size in pixels, and how wide it may be.
    pub fn title_fits(&self) -> (f64, u32) {
        let room = title_room(f64::from(self.size.0) / self.scale, self.resizable);
        (TITLE * self.scale, (room * self.scale) as u32)
    }

    fn sign(&self, part: Part, at: (f64, f64), (x, y): (f64, f64)) -> f64 {
        let scale = self.scale;
        let half = SIGN * scale / 2.0;
        let thick = (1.6 * scale).max(1.0);
        match part {
            Part::Caption => 0.0,
            Part::Minimize => line(at, (x - half, y + half), (x + half, y + half), thick),
            Part::Maximize if self.maximized => {
                let step = 2.0 * scale;
                let front = [x - half, y - half + step, x + half - step, y + half];
                let behind = [(x - half + step, y - half), (x + half, y - half)];
                let side = (x + half, y + half - step);
                frame(at, front, thick)
                    .max(line(at, behind[0], behind[1], thick))
                    .max(line(at, behind[1], side, thick))
            }
            Part::Maximize => frame(at, [x - half, y - half, x + half, y + half], thick),
            Part::Close => line(at, (x - half, y - half), (x + half, y + half), thick).max(line(
                at,
                (x + half, y - half),
                (x - half, y + half),
                thick,
            )),
        }
    }

    /// The bar's picture, each pixel blue, green, red and alpha, and nothing of it clear.
    pub fn draw(&self, title: Option<&Coverage>) -> Vec<u8> {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let scale = self.scale;
        // libadwaita's header bars.
        let (ground, ink, edge): (Color, Color, f64) = match (self.dark, self.activated) {
            (false, true) => ([1.0; 3], [0.0, 0.0, 0.024], 0.12),
            (false, false) => ([0.98, 0.98, 0.984], [0.0, 0.0, 0.024], 0.12),
            (true, true) => ([0.18, 0.18, 0.196], [1.0; 3], 0.0),
            (true, false) => ([0.133, 0.133, 0.149], [1.0; 3], 0.0),
        };
        let strong = if self.activated { 0.9 } else { 0.5 };
        let byte = |value: f64| (value * 255.0).round() as u8;
        let pixel = |color: Color| [byte(color[2]), byte(color[1]), byte(color[0]), 255];
        let mut picture = pixel(ground).repeat(width * height);
        let mut put = |x: usize, y: usize, color: Color| {
            let at = (y * width + x) * 4;
            picture[at..at + 4].copy_from_slice(&pixel(color));
        };
        let under = scale.round().max(1.0) as usize;
        for y in height.saturating_sub(under)..height {
            for x in 0..width {
                put(x, y, mixed(ground, [0.0, 0.0, 0.024], edge));
            }
        }
        if let Some(title) = title {
            let (wide, high) = (title.width as usize, title.height as usize);
            let (left, top) = (
                width.saturating_sub(wide) / 2,
                height.saturating_sub(high) / 2,
            );
            for y in 0..high.min(height - top) {
                for x in 0..wide.min(width - left) {
                    let share = f64::from(title.alpha[y * wide + x]) / 255.0;
                    if share > 0.0 {
                        put(left + x, top + y, mixed(ground, ink, share * strong));
                    }
                }
            }
        }
        for (at, part) in buttons(self.resizable).iter().enumerate() {
            let (x, y) = middle(width as f64 / scale, at);
            let (x, y) = (x * scale, y * scale);
            let radius = BUTTON * scale / 2.0;
            let round = match self.over {
                Some((over, true)) if over == *part => 0.3,
                Some((over, false)) if over == *part => 0.15,
                _ => 0.1,
            };
            let reach = |middle: f64, most: usize| {
                let from = (middle - radius - 1.0).max(0.0) as usize;
                from.min(most)..((middle + radius + 2.0).max(0.0) as usize).min(most)
            };
            for row in reach(y, height) {
                for column in reach(x, width) {
                    let here = (column as f64 + 0.5, row as f64 + 0.5);
                    let away = (here.0 - x).hypot(here.1 - y);
                    let inside = (radius + 0.5 - away).clamp(0.0, 1.0);
                    if inside > 0.0 {
                        let color = mixed(ground, ink, inside * round);
                        let sign = self.sign(*part, here, (x, y)) * strong;
                        put(column, row, mixed(color, ink, sign));
                    }
                }
            }
        }
        picture
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(scale: f64) -> Look {
        Look {
            title: "GParted".into(),
            size: (
                (400.0 * scale) as u32,
                (f64::from(HEIGHT) * scale).round() as u32,
            ),
            scale,
            resizable: true,
            maximized: false,
            activated: true,
            dark: false,
            over: None,
            words: false,
        }
    }

    #[test]
    fn x_fr9_each_button_of_a_guests_title_bar_is_where_it_is_drawn() {
        for scale in [1.0, 1.25, 2.0] {
            let look = look(scale);
            let picture = look.draw(None);
            for (at, part) in buttons(true).iter().enumerate() {
                let (x, y) = middle(400.0, at);
                assert_eq!(hit(400.0, true, (x, y)), Some(*part));
                // Its ground is darker than the bar's.
                let beside = ((x - 9.0) * scale) as usize;
                let place = ((y * scale) as usize * look.size.0 as usize + beside) * 4;
                assert!(picture[place] < 240, "{part:?} at {scale}");
            }
            assert_eq!(&picture[..4], [255; 4]);
        }
        let [left, top, right, bottom] = maximize(400.0);
        let middle = ((left + right) / 2.0, (top + bottom) / 2.0);
        assert_eq!(hit(400.0, true, middle), Some(Part::Maximize));
    }

    #[test]
    fn x_fr9_a_window_of_one_size_has_no_maximize_button() {
        let all: Vec<_> = (0..400)
            .filter_map(|x| hit(400.0, false, (f64::from(x), 10.0)))
            .collect();
        assert!(!all.contains(&Part::Maximize));
        assert_eq!(all.first(), Some(&Part::Caption));
        assert_eq!(all.last(), Some(&Part::Close));
        assert_eq!(hit(400.0, false, (10.0, f64::from(HEIGHT))), None);
    }

    #[test]
    fn x_fr9_the_title_is_in_the_middle_and_under_no_button() {
        let look = look(1.0);
        let (_, most) = look.title_fits();
        let title = Coverage {
            width: most,
            height: 1,
            alpha: vec![255; most as usize],
        };
        let picture = look.draw(Some(&title));
        let row = look.size.1 as usize / 2 - 1;
        let line: Vec<bool> = (0..400)
            .map(|x| picture[(row * 400 + x) * 4] < 60)
            .collect();
        let first = line.iter().position(|ink| *ink).unwrap();
        assert!(first > 50);
        assert_eq!(
            hit(400.0, true, ((400 - first) as f64, 10.0)),
            Some(Part::Caption)
        );
        // A narrow window has room for its buttons alone.
        let narrow = Look {
            size: (120, 37),
            ..look
        };
        assert_eq!(narrow.title_fits().1, 0);
        narrow.draw(None);
    }
}
