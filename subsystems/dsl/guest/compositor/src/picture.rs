//! Small pictures an app draws with the CPU: cursors and icons.

use dsx_base::png::{encode, Rgba};

/// A picture of premultiplied RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    fn at(&self, x: u32, y: u32) -> &[u8] {
        let at = (y.min(self.height - 1) * self.width + x.min(self.width - 1)) as usize * 4;
        &self.rgba[at..at + 4]
    }

    /// The picture at another size, each pixel mixed from the four it lies between.
    pub fn sized(self, width: u32, height: u32) -> Picture {
        if (width, height) == (self.width, self.height)
            || self.width == 0
            || self.height == 0
            || width == 0
            || height == 0
        {
            return self;
        }
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        let place = |to: u32, size: u32, from: u32| {
            let at = ((to as f32 + 0.5) * from as f32 / size as f32 - 0.5).max(0.0);
            (at as u32, at.fract())
        };
        for y in 0..height {
            let (top, down) = place(y, height, self.height);
            for x in 0..width {
                let (left, across) = place(x, width, self.width);
                for channel in 0..4 {
                    let one = |x, y| f32::from(self.at(x, y)[channel]);
                    let above = one(left, top) * (1.0 - across) + one(left + 1, top) * across;
                    let below =
                        one(left, top + 1) * (1.0 - across) + one(left + 1, top + 1) * across;
                    rgba.push((above * (1.0 - down) + below * down).round() as u8);
                }
            }
        }
        Picture {
            width,
            height,
            rgba,
        }
    }

    /// The picture as a PNG, whose colors are not multiplied.
    pub fn png(mut self) -> Vec<u8> {
        for pixel in self.rgba.chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            if alpha > 0 && alpha < 255 {
                for color in &mut pixel[..3] {
                    *color = ((u32::from(*color) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        encode(
            &Rgba {
                width: self.width,
                height: self.height,
                pixels: self.rgba,
            },
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halves() -> Picture {
        Picture {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 255, 100, 0, 0, 255],
        }
    }

    #[test]
    fn lfr5_a_cursor_drawn_for_another_scale_gets_the_windows_size() {
        let larger = halves().sized(4, 2);
        assert_eq!((larger.width, larger.height), (4, 2));
        let reds: Vec<u8> = larger.rgba.chunks_exact(4).map(|pixel| pixel[0]).collect();
        assert_eq!(reds, [0, 25, 75, 100, 0, 25, 75, 100]);
        assert_eq!(halves().sized(2, 1), halves());
    }

    #[test]
    fn lfr4_an_icon_goes_out_with_its_own_colors() {
        let half = Picture {
            width: 1,
            height: 1,
            rgba: vec![64, 0, 128, 128],
        };
        let back = dsx_base::png::decode(&half.png()).unwrap();
        assert_eq!(back.pixels, [128, 0, 255, 128]);
    }
}
