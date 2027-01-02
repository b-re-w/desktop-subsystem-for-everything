//! The picture of a pointer that an app made itself, from two that Windows draws of it: one on black and one on white.
//! Windows has pointers of several kinds (with how much each point covers, with a mask, of black and white alone), and it
//! draws them all in the same way.

/// Red, green, blue and how much it covers, the colours multiplied by that, from the points of both pictures, which are
/// blue, green, red and nothing.
///
/// A point that turns what is behind it into the opposite is lighter on black than on white. No picture says that, so it is
/// black, as most of these are beams and crosses over something bright.
pub fn picture(on_black: &[u8], on_white: &[u8]) -> Vec<u8> {
    let points = on_black.chunks_exact(4).zip(on_white.chunks_exact(4));
    let points = points.flat_map(|(black, white)| {
        if (0..3).any(|at| white[at] < black[at]) {
            return [0, 0, 0, 255];
        }
        // What is behind shines through by as much as the two differ.
        let through = (0..3).map(|at| white[at] - black[at]).min().unwrap_or(0);
        let covers = 255 - through;
        let [blue, green, red] = [0, 1, 2].map(|at| black[at].min(covers));
        [red, green, blue, covers]
    });
    points.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr6_the_picture_of_an_apps_own_pointer_is_what_windows_draws_of_it() {
        let on = |behind: u8, colour: [u8; 3], covers: u8| {
            let mixed = colour.map(|part| {
                let (part, covers) = (u32::from(part), u32::from(covers));
                ((part * covers + u32::from(behind) * (255 - covers)) / 255) as u8
            });
            [mixed[2], mixed[1], mixed[0], 0]
        };
        let draws = |colour, covers| picture(&on(0, colour, covers), &on(255, colour, covers));
        assert_eq!(draws([10, 20, 30], 255), [10, 20, 30, 255]);
        assert_eq!(draws([10, 20, 30], 0), [0, 0, 0, 0]);
        let half = draws([200, 100, 0], 128);
        let expected = [100, 50, 0, 128];
        let is_near = |(one, other): (&u8, &u8)| one.abs_diff(*other) <= 1;
        assert!(half.iter().zip(&expected).all(is_near), "{half:?}");
        // No colour is more than what it covers.
        assert!(half[..3].iter().all(|part| *part <= half[3]));
        // White on black and black on white: the opposite of what is there.
        assert_eq!(picture(&[255, 255, 255, 0], &[0; 4]), [0, 0, 0, 255]);
        assert_eq!(picture(&[0; 8], &[0; 8]).len(), 8);
    }
}
