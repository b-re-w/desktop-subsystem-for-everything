//! An app's images as the host's icon files. A drawing is drawn at each size the host shows; a
//! picture stays the bytes it is, unless it is larger than the host takes.

use dsl_integration_protocol::{icon::Image, Icon};
use dsx_base::icon_files;
use dsx_base::png::{self, Rgba};
use resvg::{tiny_skia, usvg};

/// The sizes Windows shows an icon at, up to the largest one its files take.
const WINDOWS: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

/// The sizes macOS shows an icon at.
const MAC: [u32; 7] = [16, 32, 64, 128, 256, 512, 1024];

/// The size a Linux host's mixer is given a drawing at: it takes pictures alone.
const LINUX: u32 = 64;

/// The largest drawing that is read, in bytes.
const MAX_DRAWING: usize = 4 << 20;

/// A `.ico` file of `icons`. `None` when there is no image in them.
pub fn windows(icons: &[Icon]) -> Option<Vec<u8>> {
    let images = images(icons, &WINDOWS, 256);
    icon_files::ico(&slices(&images)).ok()
}

/// An `.icns` file of `icons`. `None` when there is no image in them.
pub fn mac(icons: &[Icon]) -> Option<Vec<u8>> {
    let images = images(icons, &MAC, 1024);
    icon_files::icns(&slices(&images)).ok()
}

/// The files of `icons` in an icon theme: the folder in it, the ending and the bytes.
pub fn linux(icons: &[Icon]) -> Vec<(String, &'static str, Vec<u8>)> {
    let sized = |png: Vec<u8>| {
        let (size, _) = png::size(&png)?;
        Some((format!("{size}x{size}"), "png", png))
    };
    let mut files: Vec<_> = images(icons, &[LINUX], 1024)
        .into_iter()
        .filter_map(sized)
        .collect();
    if let Some(drawing) = drawing(icons).filter(|bytes| tree(bytes).is_some()) {
        files.push(("scalable".into(), "svg", drawing.to_vec()));
    }
    files
}

fn slices(images: &[Vec<u8>]) -> Vec<&[u8]> {
    images.iter().map(Vec::as_slice).collect()
}

fn drawing(icons: &[Icon]) -> Option<&[u8]> {
    icons.iter().find_map(|icon| match &icon.image {
        Some(Image::Svg(bytes)) if bytes.len() <= MAX_DRAWING => Some(&bytes[..]),
        _ => None,
    })
}

/// The images as square PNGs, each size once and none larger than `most`: a drawing at each of
/// `sizes`, or else the pictures there are.
fn images(icons: &[Icon], sizes: &[u32], most: u32) -> Vec<Vec<u8>> {
    if let Some(tree) = drawing(icons).and_then(tree) {
        return sizes.iter().filter_map(|size| draw(&tree, *size)).collect();
    }
    let mut found: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut large: Option<(u32, &[u8])> = None;
    for icon in icons {
        let Some(Image::Png(bytes)) = &icon.image else {
            continue;
        };
        let Some((width, height)) = png::size(bytes) else {
            continue;
        };
        if width != height || width > most {
            let size = width.max(height);
            if large.is_none_or(|(known, _)| size < known) {
                large = Some((size, bytes));
            }
        } else if !found.iter().any(|(size, _)| *size == width) {
            found.push((width, bytes.to_vec()));
        }
    }
    if found.is_empty() {
        let fitted = large.and_then(|(_, bytes)| fit(&png::decode(bytes).ok()?, most));
        return fitted.into_iter().collect();
    }
    found.into_iter().map(|(_, bytes)| bytes).collect()
}

fn tree(drawing: &[u8]) -> Option<usvg::Tree> {
    let mut options = usvg::Options::default();
    // A drawing names no file of the host's: what it shows is in it.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    usvg::Tree::from_data(drawing, &options).ok()
}

/// The drawing in the middle of a square of `size` pixels.
fn draw(tree: &usvg::Tree, size: u32) -> Option<Vec<u8>> {
    let mut pixels = tiny_skia::Pixmap::new(size, size)?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let side = size as f32;
    let scale = side / width.max(height);
    let place = tiny_skia::Transform::from_scale(scale, scale)
        .post_translate((side - width * scale) / 2.0, (side - height * scale) / 2.0);
    resvg::render(tree, place, &mut pixels.as_mut());
    let plain = pixels.pixels().iter().flat_map(|pixel| {
        let colour = pixel.demultiply();
        [colour.red(), colour.green(), colour.blue(), colour.alpha()]
    });
    let image = Rgba {
        width: size,
        height: size,
        pixels: plain.collect(),
    };
    Some(png::encode(&image, true))
}

/// The picture in the middle of a square of at most `most` pixels, each pixel the mean of those
/// it stands for.
fn fit(image: &Rgba, most: u32) -> Option<Vec<u8>> {
    let from = image.width.max(image.height);
    let size = from.min(most);
    let (left, top) = ((from - image.width) / 2, (from - image.height) / 2);
    let at = |x: u32, y: u32| -> [u64; 4] {
        let (Some(x), Some(y)) = (x.checked_sub(left), y.checked_sub(top)) else {
            return [0; 4];
        };
        if x >= image.width || y >= image.height {
            return [0; 4];
        }
        let start = (y as usize * image.width as usize + x as usize) * 4;
        std::array::from_fn(|part| u64::from(image.pixels[start + part]))
    };
    let edge = |step: u32| (u64::from(step) * u64::from(from) / u64::from(size)) as u32;
    let mut pixels = Vec::with_capacity(size as usize * size as usize * 4);
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut opaque, mut count) = ([0u64; 3], 0, 0);
            for v in edge(y)..edge(y + 1) {
                for u in edge(x)..edge(x + 1) {
                    let [red, green, blue, alpha] = at(u, v);
                    for (sum, part) in sum.iter_mut().zip([red, green, blue]) {
                        *sum += part * alpha;
                    }
                    opaque += alpha;
                    count += 1;
                }
            }
            pixels.extend(sum.map(|sum| sum.checked_div(opaque).unwrap_or(0) as u8));
            pixels.push((opaque / count) as u8);
        }
    }
    let image = Rgba {
        width: size,
        height: size,
        pixels,
    };
    Some(png::encode(&image, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">
        <rect width="20" height="10" fill="#ff0000"/><image href="/etc/x.png" width="9" height="9"/>
        </svg>"##;

    fn picture(width: u32, height: u32) -> Vec<u8> {
        let image = Rgba {
            width,
            height,
            pixels: [10, 20, 30, 255].repeat((width * height) as usize),
        };
        png::encode(&image, true)
    }

    fn svg() -> Icon {
        Icon {
            image: Some(Image::Svg(DRAWING.as_bytes().to_vec())),
        }
    }

    fn png(width: u32, height: u32) -> Icon {
        Icon {
            image: Some(Image::Png(picture(width, height))),
        }
    }

    #[test]
    fn lfr5_a_drawing_is_drawn_at_every_size_the_host_shows() {
        let images = images(&[svg()], &WINDOWS, 256);
        let sizes: Vec<_> = images.iter().map(|png| png::size(png).unwrap().0).collect();
        assert_eq!(sizes, WINDOWS);
        let drawn = png::decode(&images[7]).unwrap();
        let at = |x: usize, y: usize| &drawn.pixels[(y * 256 + x) * 4..][..4];
        assert_eq!(at(128, 128), [255, 0, 0, 255]);
        // It is twice as wide as high: above it there is nothing.
        assert_eq!(at(128, 10)[3], 0);
        assert!(windows(&[svg()]).is_some() && mac(&[svg()]).is_some());
    }

    #[test]
    fn lfr5_a_picture_stays_as_it_is_and_one_too_large_is_made_to_fit() {
        assert_eq!(images(&[png(48, 48)], &WINDOWS, 256), [picture(48, 48)]);
        let fitted = images(&[png(512, 256)], &WINDOWS, 256);
        let fitted = png::decode(&fitted[0]).unwrap();
        assert_eq!((fitted.width, fitted.height), (256, 256));
        let at = |y: usize| &fitted.pixels[(y * 256 + 128) * 4..][..4];
        assert_eq!(at(128), [10, 20, 30, 255]);
        assert_eq!(at(10)[3], 0);
        assert!(windows(&[]).is_none());
    }

    #[test]
    fn lfr5_a_linux_hosts_theme_has_the_drawing_and_a_picture_for_the_mixer() {
        let files = linux(&[svg()]);
        let folders: Vec<_> = files.iter().map(|(folder, ..)| folder.as_str()).collect();
        assert_eq!(folders, ["64x64", "scalable"]);
        assert_eq!(files[1].2, DRAWING.as_bytes());
        assert_eq!(linux(&[png(48, 48)]).len(), 1);
    }
}
