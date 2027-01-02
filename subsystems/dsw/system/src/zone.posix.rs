//! The time zone on a host whose system says it otherwise than Windows does.

use dsw_nt::zone::Zone;

/// None: the guest keeps the one that its own settings have. The host names a zone as the public list of them does, and
/// Windows has names of its own.
pub fn now() -> Option<Zone> {
    None
}
