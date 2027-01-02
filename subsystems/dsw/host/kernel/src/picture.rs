//! The picture of a guest, for whoever wants to see whether it shows anything: the parts that come are put together, and
//! somebody who asks gets them in a file. It is what the guest's system draws, so it goes nowhere else.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use dsw_nt::screen::{Screen, POINT};
use dsx_base::png::{encode, Rgba};

/// How large the guest's screen is until it is the one of a window of the host's.
const SIZE: (u32, u32) = (1280, 800);

#[derive(Default)]
struct Shown {
    width: u32,
    height: u32,
    /// Blue, green, red and nothing, line after line.
    points: Vec<u8>,
    is_shown: bool,
    /// How many whole pictures came, and how many bytes of them while somebody looked.
    pictures: u64,
    bytes: u64,
    /// What the driver told of itself, and how often each.
    told: HashMap<String, u64>,
}

pub struct Picture {
    shown: Mutex<Shown>,
    size: (u32, u32),
    /// Somebody wants to see it. What nobody does is not kept.
    is_wanted: bool,
    /// Whoever shows the windows there looks at it too.
    #[cfg(windows)]
    glass: Option<std::sync::Arc<crate::glass::Glass>>,
}

impl Default for Picture {
    fn default() -> Self {
        Picture::new(SIZE, true)
    }
}

impl Screen for Picture {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn mode(&self, width: u32, height: u32) {
        println!("the guest shows {width} by {height} points");
        let mut shown = self.shown();
        // The last picture stays to be seen when there are none any more.
        if width != 0 && height != 0 {
            (shown.width, shown.height) = (width, height);
            let height = if self.is_wanted { height } else { 0 };
            shown.points = vec![0; width as usize * height as usize * POINT];
        }
    }

    fn shown(&self, is_shown: bool) {
        self.shown().is_shown = is_shown;
    }

    fn is_looked_at(&self) -> bool {
        #[cfg(windows)]
        if self.glass.as_ref().is_some_and(|glass| glass.is_there()) {
            return true;
        }
        self.is_wanted
    }

    fn points(&self, left: u32, line: u32, points: &[u8]) {
        #[cfg(windows)]
        if let Some(glass) = &self.glass {
            glass.points(left, line, points);
        }
        let mut shown = self.shown();
        let at = (line as usize * shown.width as usize + left as usize) * POINT;
        let is_in_line = left as usize + points.len() / POINT <= shown.width as usize;
        shown.bytes += points.len() as u64;
        let into = shown.points.get_mut(at..at + points.len());
        if let Some(into) = into.filter(|_| is_in_line) {
            into.copy_from_slice(points);
        }
    }

    fn whole(&self) {
        #[cfg(windows)]
        if let Some(glass) = &self.glass {
            glass.whole();
        }
        self.shown().pictures += 1;
    }

    fn tells(&self, what: &str) {
        let mut shown = self.shown();
        let times = shown.told.entry(what.to_owned()).or_default();
        *times += 1;
        // Some of it comes again with every change of what is shown.
        if *times == 1 {
            crate::steps::came(&format!("the screen's driver: {what}"));
        }
    }
}

impl Picture {
    fn shown(&self) -> MutexGuard<'_, Shown> {
        self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// That of a guest whose screen has `size` points.
    pub fn new(size: (u32, u32), is_wanted: bool) -> Picture {
        Picture {
            shown: Mutex::default(),
            size,
            is_wanted,
            #[cfg(windows)]
            glass: None,
        }
    }

    /// That of a guest whose windows are shown, as `glass` has it.
    #[cfg(windows)]
    pub fn behind(glass: &std::sync::Arc<crate::glass::Glass>, is_wanted: bool) -> Picture {
        Picture {
            glass: Some(std::sync::Arc::clone(glass)),
            ..Picture::new(glass.size(), is_wanted)
        }
    }

    /// The picture as it is now. `None` before there was one.
    fn image(&self) -> Option<Rgba> {
        let shown = self.shown();
        let points = shown.points.chunks_exact(POINT);
        let pixels = points.flat_map(|one| [one[2], one[1], one[0], 0xFF]);
        (shown.pictures > 0 && self.is_wanted).then(|| Rgba {
            width: shown.width,
            height: shown.height,
            pixels: pixels.collect(),
        })
    }

    /// Says what came, and puts the picture as it is now into the file `into`, if one is named.
    pub fn tell(&self, into: Option<&Path>) {
        {
            let shown = self.shown();
            println!(
                "{} pictures of {} by {} points came, {} KiB of them looked at{}",
                shown.pictures,
                shown.width,
                shown.height,
                shown.bytes / 1024,
                match shown.is_shown {
                    true => "",
                    false => ", and the last is not to be seen",
                }
            );
        }
        for (what, times) in self.shown().told.iter().filter(|(_, times)| **times > 1) {
            println!("the screen's driver told {times} times: {what}");
        }
        let Some(into) = into else {
            return;
        };
        let Some(image) = self.image() else {
            println!("there is no picture for {}", into.display());
            return;
        };
        match std::fs::write(into, encode(&image, false)) {
            Ok(()) => println!("the picture is in {}", into.display()),
            Err(why) => println!("the picture did not go into {}: {why}", into.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_the_parts_that_come_make_one_picture() {
        let picture = Picture::default();
        picture.mode(3, 2);
        assert!(picture.image().is_none());
        picture.points(1, 1, &[1, 2, 3, 0, 4, 5, 6, 0]);
        // Behind the end of a line, and behind the last one.
        picture.points(2, 0, &[9; 8]);
        picture.points(0, 2, &[9; 4]);
        picture.whole();
        let image = picture.image().unwrap();
        assert_eq!((image.width, image.height), (3, 2));
        let black = [0, 0, 0, 255];
        let expected = [black, black, black, black, [3, 2, 1, 255], [6, 5, 4, 255]];
        assert_eq!(image.pixels, expected.concat());
        // When it shows nothing any more, the last one is still there.
        picture.mode(0, 0);
        assert_eq!(picture.image().unwrap(), image);
        // Nobody reads what nobody wants to see.
        assert!(picture.is_looked_at());
        assert!(!Picture::new(SIZE, false).is_looked_at());
    }
}
