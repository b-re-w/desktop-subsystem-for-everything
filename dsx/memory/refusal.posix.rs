//! These hosts promise more memory than they have: a call is not refused for that.

pub(super) fn has_room(_len: u64) -> bool {
    true
}

pub(super) fn physical_comes(_at_most: std::time::Duration) -> super::Physical {
    super::Physical::Not
}

pub(super) fn is_refusal(_why: &std::io::Error) -> bool {
    false
}
