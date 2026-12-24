//! When the host's screen refreshes, for the guest's frame callbacks.
//!
//! The host says where its screen is in its refresh only when that changed; between two of
//! those messages the refreshes are counted from here. Nothing is counted while no window has
//! drawn: the next refresh is asked for only once a frame waits for it.

use std::time::{Duration, Instant};

/// Before the host says anything, a refresh at 60 Hz.
const PERIOD: Duration = Duration::from_nanos(16_666_667);
/// Faster than any screen; a shorter period is not believed.
const SHORTEST: Duration = Duration::from_millis(1);

#[derive(Debug, Clone, Copy)]
pub struct Clock {
    blank: Instant,
    period: Duration,
}

impl Clock {
    pub fn new(now: Instant) -> Clock {
        Clock {
            blank: now,
            period: PERIOD,
        }
    }

    /// The host said at `now` that its screen refreshed `since_ns` ago, every `period_ns`
    /// (0: it does not know).
    pub fn told(&mut self, now: Instant, since_ns: i64, period_ns: i64) {
        let since = Duration::from_nanos(since_ns.max(0) as u64);
        self.blank = now.checked_sub(since).unwrap_or(now);
        let period = Duration::from_nanos(period_ns.max(0) as u64);
        if period >= SHORTEST {
            self.period = period;
        }
    }

    pub fn period(&self) -> Duration {
        self.period
    }

    /// The first refresh after `now`.
    pub fn next(&self, now: Instant) -> Instant {
        let since = now.saturating_duration_since(self.blank).as_nanos();
        let period = self.period.as_nanos();
        let left = period - since % period;
        now + Duration::from_nanos(left as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr4_frames_follow_the_hosts_screen() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        let ms = Duration::from_millis;
        // A 100 Hz screen that refreshed 4 ms before the message came.
        clock.told(start + ms(100), 4_000_000, 10_000_000);
        assert_eq!(clock.next(start + ms(100)), start + ms(106));
        assert_eq!(clock.next(start + ms(106)), start + ms(116));
        assert_eq!(clock.next(start + ms(1000)), start + ms(1006));
        // A host that does not know the period leaves the one before.
        clock.told(start + ms(200), 0, 0);
        assert_eq!(clock.period(), ms(10));
    }
}
