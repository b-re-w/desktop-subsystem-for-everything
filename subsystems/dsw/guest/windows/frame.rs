//! Where a window is as the user sees it.

/// Left, top, right and bottom.
pub type Place = [i32; 4];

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
}
