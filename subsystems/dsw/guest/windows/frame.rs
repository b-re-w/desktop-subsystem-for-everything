//! Where a window is as the user sees it, and how its picture is told from one that Windows captures.

/// Left, top, right and bottom.
pub type Place = [i32; 4];

/// What the buffer of a window says whose picture is printed when something new is seen of it, and not captured: whoever
/// shows it says only then that the last one was read.
pub const PRINTED: u32 = 2;

/// How wide the edges of a window are at 96 dots an inch that only take the pointer: 4 to drag and 4 that Windows adds.
const EDGE: i32 = 8;
const PLAIN_DPI: i32 = 96;

/// The place `seen` of a window whose place with its edges is `whole`, on a screen of `dpi` dots an inch. `None` where it
/// cannot be that window's: Windows' compositor says it, which hears of a window that opens, moves or is drawn for another
/// scale later than everybody else, and tells nobody when it has.
pub fn seen(whole: Place, seen: Place, dpi: u32) -> Option<Place> {
    // One point for what is rounded at a scale.
    let most = EDGE.saturating_mul(dpi.min(960) as i32) / PLAIN_DPI + 1;
    let edges = [
        seen[0].saturating_sub(whole[0]),
        seen[1].saturating_sub(whole[1]),
        whole[2].saturating_sub(seen[2]),
        whole[3].saturating_sub(seen[3]),
    ];
    let is_its = edges.iter().all(|edge| (0..=most).contains(edge));
    is_its.then_some(seen)
}

/// The part of two pictures of `size` that differs, line after line of four bytes a point. `None` where nothing does.
pub fn differs(one: &[u8], other: &[u8], (width, _): (u32, u32)) -> Option<Place> {
    let line = width as usize * 4;
    let lines = || one.chunks_exact(line).zip(other.chunks_exact(line));
    let top = lines().position(|(one, other)| one != other)?;
    let bottom = lines().rposition(|(one, other)| one != other)?;
    let (mut left, mut right) = (width as usize, 0);
    for (one, other) in lines().take(bottom + 1).skip(top) {
        let points = || one.chunks_exact(4).zip(other.chunks_exact(4));
        let is_new = |(one, other): (&[u8], &[u8])| one != other;
        if let Some(first) = points().take(left).position(is_new) {
            left = first;
        }
        if let Some(last) = points().skip(right).rposition(is_new) {
            right += last + 1;
        }
    }
    Some([left, top, right, bottom + 1].map(|side| side as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_a_place_that_is_not_the_windows_is_not_believed() {
        let whole = [93, 100, 507, 407];
        assert_eq!(
            seen(whole, [100, 100, 500, 400], 96),
            Some([100, 100, 500, 400])
        );
        assert_eq!(seen(whole, whole, 96), Some(whole));
        // At twice the scale the edges are as much wider.
        let (large, inside) = ([86, 100, 1914, 1214], [100, 100, 1900, 1200]);
        assert_eq!(seen(large, inside, 192), Some(inside));
        assert_eq!(seen(large, inside, 96), None);
        // Half as large, as before the compositor heard of the scale, and where the window was before it was moved.
        assert_eq!(seen(large, [100, 100, 1000, 650], 192), None);
        assert_eq!(seen(whole, [-101, 100, 299, 400], 96), None);
        assert_eq!(seen(whole, [0; 4], 96), None);
        assert_eq!(
            seen([i32::MIN; 4], [i32::MAX; 4], u32::MAX),
            None,
            "numbers that go over"
        );
    }

    #[test]
    fn w_fr5_only_what_is_new_of_a_printed_picture_is_told() {
        let size = (5, 4);
        let old = vec![7u8; 80];
        assert_eq!(differs(&old, &old, size), None);
        let with = |points: &[(usize, usize)]| {
            let mut new = old.clone();
            for (x, y) in points {
                new[(y * 5 + x) * 4 + 2] = 9;
            }
            differs(&old, &new, size)
        };
        assert_eq!(with(&[(0, 0)]), Some([0, 0, 1, 1]));
        assert_eq!(with(&[(4, 3)]), Some([4, 3, 5, 4]));
        assert_eq!(with(&[(3, 1), (1, 2)]), Some([1, 1, 4, 3]));
        assert_eq!(with(&[(1, 1), (3, 2)]), Some([1, 1, 4, 3]));
        assert_eq!(with(&[(0, 0), (4, 3)]), Some([0, 0, 5, 4]));
    }
}
