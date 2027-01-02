//! The scale that everything in the guest is drawn at: that of the host's main monitor when the guest starts. The host says it
//! in the words of the start, as the name of the account ([`crate::account`]). Windows takes it when a user logs on, and knows
//! no documented way to change it after that.

/// The word of the start that has the scale behind it, in points for an inch: 96 is 100%.
pub const WORD: &str = "DSWSCALE=";

/// Whether Windows draws at such a scale: from 100% to 500%.
fn is_scale(dpi: u32) -> bool {
    (96..=480).contains(&dpi)
}

/// The word of a start that says `dpi`. `None` for one that Windows does not draw at.
pub fn word(dpi: u32) -> Option<String> {
    is_scale(dpi).then(|| format!("{WORD}{dpi}"))
}

/// The scale that the words of a start say.
pub fn said(words: &str) -> Option<u32> {
    let digits = words.split_ascii_whitespace().find_map(|one| {
        let (head, rest) = one.split_at_checked(WORD.len())?;
        head.eq_ignore_ascii_case(WORD).then_some(rest)
    })?;
    digits.parse().ok().filter(|dpi| is_scale(*dpi))
}

/// The word of the start that has the part of the main monitor behind it that is for windows: left, top, right and bottom from
/// the monitor's corner. A window that its app gives no size is made by it, so the first one has to find it there.
pub const WORK: &str = "DSWWORK=";

pub fn work([left, top, right, bottom]: [i32; 4]) -> Option<String> {
    let is_part = 0 <= left && left < right && 0 <= top && top < bottom;
    is_part.then(|| format!("{WORK}{left},{top},{right},{bottom}"))
}

/// The part that the words of a start say.
pub fn said_work(words: &str) -> Option<[i32; 4]> {
    let sides = words.split_ascii_whitespace().find_map(|one| {
        let (head, rest) = one.split_at_checked(WORK.len())?;
        head.eq_ignore_ascii_case(WORK).then_some(rest)
    })?;
    let sides: Option<Vec<i32>> = sides.split(',').map(|side| side.parse().ok()).collect();
    let sides: [i32; 4] = sides?.try_into().ok()?;
    work(sides).map(|_| sides)
}

/// How large the screen is where everything is drawn at `dpi`, so that a window that fills any of `monitors` fits on it: each
/// has its size and its own scale.
pub fn screen(monitors: &[((u32, u32), u32)], dpi: u32) -> Option<(u32, u32)> {
    let side = |length: u32, of: u32| {
        let length = u64::from(length) * u64::from(dpi);
        length.div_ceil(u64::from(of.max(1))).min(16384) as u32
    };
    let all = monitors.iter();
    let all = all.map(|((width, height), of)| (side(*width, *of), side(*height, *of)));
    let most = all.reduce(|all, one| (all.0.max(one.0), all.1.max(one.1)))?;
    (most.0 != 0 && most.1 != 0).then_some(most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_a_start_says_the_scale_and_only_one_that_windows_draws_at() {
        let words = format!("TESTSIGNING {} OTHER", word(192).unwrap());
        assert_eq!(said(&words), Some(192));
        assert_eq!(said(&words.to_lowercase()), Some(192));
        assert_eq!((word(95), word(481)), (None, None));
        for wrong in ["", "DSWSCALE=", "DSWSCALE=x", "DSWSCALE=0", "DSWSCALE=9600"] {
            assert_eq!(said(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn w_fr5_a_start_says_how_much_of_the_main_monitor_is_for_windows() {
        let part = [0, 0, 2880, 1704];
        let words = format!("OTHER {} DSWSCALE=192", work(part).unwrap());
        assert_eq!(said_work(&words), Some(part));
        assert_eq!(said_work(&words.to_lowercase()), Some(part));
        assert_eq!(work([0, 0, 0, 5]), None);
        for wrong in [
            "",
            "DSWWORK=",
            "DSWWORK=1,2,3",
            "DSWWORK=0,0,5,5,5",
            "DSWWORK=5,0,1,9",
        ] {
            assert_eq!(said_work(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn w_fr5_a_window_that_fills_any_monitor_fits_on_the_screen() {
        let notebook = ((2880, 1800), 192);
        let plain = ((1920, 1080), 96);
        assert_eq!(screen(&[notebook], 192), Some((2880, 1800)));
        assert_eq!(screen(&[notebook, plain], 192), Some((3840, 2160)));
        assert_eq!(screen(&[notebook, plain], 96), Some((1920, 1080)));
        assert_eq!(screen(&[], 96), None);
        assert_eq!(screen(&[((0, 0), 96)], 96), None);
    }
}
