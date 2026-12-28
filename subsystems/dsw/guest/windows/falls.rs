//! When something that ended is started again, and when it is enough.

use std::time::Duration;

/// What ended sooner than this did not get to its work.
const SOON: Duration = Duration::from_secs(10);
/// How often in a row that may be.
const MOST: u32 = 3;

/// How often something ended right after it began.
#[derive(Debug, Default)]
pub struct Falls(u32);

impl Falls {
    /// It ended after it had `lived` so long. Whether it is to be started again.
    pub fn may_begin_again(&mut self, lived: Duration) -> bool {
        self.0 = if lived < SOON { self.0 + 1 } else { 0 };
        self.0 < MOST
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_what_ends_right_away_is_started_again_only_so_often() {
        let mut falls = Falls::default();
        assert!(falls.may_begin_again(Duration::ZERO));
        assert!(falls.may_begin_again(Duration::ZERO));
        // One that got to its work makes up for those before.
        assert!(falls.may_begin_again(SOON));
        assert!(falls.may_begin_again(Duration::ZERO));
        assert!(falls.may_begin_again(Duration::ZERO));
        assert!(!falls.may_begin_again(Duration::ZERO));
    }
}
