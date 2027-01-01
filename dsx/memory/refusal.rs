//! Whether the host has more memory to give, and which of its errors say that it has not.
//!
//! A host that promises memory before it is used (Windows, whose promise is a commit) refuses a
//! promise it could not keep. That is no fault of who asked: the guest's kernel frees memory or
//! ends a program, and asks again. The other hosts promise more than they have and answer a touch
//! instead, so here nothing of theirs is a refusal.

#[cfg_attr(windows, path = "refusal.mingw.rs")]
#[cfg_attr(not(windows), path = "refusal.posix.rs")]
mod host;

/// Whether the host would promise `len` bytes more now. It is asked by having it promise them and
/// letting go of them at once, so what the host can still grow by (its page file) counts, and so
/// does a limit that somebody else set for this process.
pub fn has_room(len: u64) -> bool {
    host::has_room(len)
}

/// What waiting for the host's physical memory came to ([`physical_comes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Physical {
    /// The host has plenty of it, and nobody waited.
    There,
    /// It was short, and is plenty now.
    Came,
    /// It is short still, or the host does not say.
    Not,
}

/// Waits until the host says that its physical memory is no longer short, for `at_most` of time. It is for
/// what the host refuses for want of that, and not of what it can promise: a hypervisor takes its own of it.
pub fn physical_comes(at_most: std::time::Duration) -> Physical {
    host::physical_comes(at_most)
}

/// Makes with `make` what the host may have no memory for now, which `refused` knows an error for, and tries
/// again as `comes` says that there is some. Where there is plenty, something else was short that nothing
/// tells of, and each try asks the host to find it: so it is given `TRIES` of them and no more.
pub fn until_there_is_room<T, E>(
    mut make: impl FnMut() -> Result<T, E>,
    refused: impl Fn(&E) -> bool,
    mut comes: impl FnMut() -> Physical,
) -> Result<T, E> {
    const TRIES: usize = 3;
    let mut tries = 0;
    loop {
        match make() {
            Err(why) if refused(&why) => match comes() {
                Physical::Came => {}
                Physical::There if tries < TRIES => tries += 1,
                _ => return Err(why),
            },
            done => return done,
        }
    }
}

/// Whether `why` says that the host has no more memory to promise now.
pub fn is_refusal(why: &std::io::Error) -> bool {
    host::is_refusal(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How often something that the host refuses `times` times was asked for, and whether it was made.
    fn asked(times: usize, comes: Physical) -> (usize, bool) {
        let mut asked = 0;
        let made = until_there_is_room(
            || {
                asked += 1;
                if asked > times {
                    Ok(())
                } else {
                    Err("no room")
                }
            },
            |why| *why == "no room",
            || comes,
        );
        (asked, made.is_ok())
    }

    #[test]
    fn x_nfr5_what_the_host_has_no_memory_for_now_is_made_once_it_has() {
        assert_eq!(asked(0, Physical::Not), (1, true));
        assert_eq!(asked(1, Physical::Came), (2, true));
        assert_eq!(asked(9, Physical::Came), (10, true));
        assert_eq!(asked(2, Physical::There), (3, true));
        // Neither without end, nor again where nothing came.
        assert_eq!(asked(9, Physical::There), (4, false));
        assert_eq!(asked(1, Physical::Not), (1, false));
        // Another error is no question of memory.
        let other = until_there_is_room(|| Err::<(), _>("broken"), |_| false, || Physical::Came);
        assert_eq!(other, Err("broken"));
    }
}
