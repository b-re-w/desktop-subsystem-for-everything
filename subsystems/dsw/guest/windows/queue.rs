//! What the service has to see to, in its order. What an agent says waits while there is much of it, so that one that says
//! too much is held up at its pipe. What the system says never waits.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// How much may wait before an agent does.
const MOST: usize = 64;

pub struct Queue<T> {
    all: Mutex<VecDeque<T>>,
    changed: Condvar,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Queue {
            all: Mutex::default(),
            changed: Condvar::new(),
        }
    }
}

impl<T> Queue<T> {
    fn all(&self) -> MutexGuard<'_, VecDeque<T>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, all: MutexGuard<'a, VecDeque<T>>) -> MutexGuard<'a, VecDeque<T>> {
        self.changed
            .wait(all)
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn put(&self, one: T) {
        self.all().push_back(one);
        self.changed.notify_all();
    }

    /// As [`Queue::put`], once there is room.
    pub fn put_later(&self, one: T) {
        let mut all = self.all();
        while all.len() >= MOST {
            all = self.wait(all);
        }
        all.push_back(one);
        drop(all);
        self.changed.notify_all();
    }

    /// The next one, which is waited for.
    pub fn take(&self) -> T {
        let mut all = self.all();
        loop {
            if let Some(one) = all.pop_front() {
                drop(all);
                self.changed.notify_all();
                return one;
            }
            all = self.wait(all);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_who_says_much_waits_and_the_system_does_not() {
        let queue = Queue::default();
        std::thread::scope(|threads| {
            threads.spawn(|| (0..MOST + 9).for_each(|one| queue.put_later(one)));
            while queue.all().len() < MOST {
                std::thread::yield_now();
            }
            queue.put(1000);
            assert_eq!(queue.all().len(), MOST + 1);
            let all: Vec<_> = (0..MOST + 10).map(|_| queue.take()).collect();
            assert_eq!((all[0], all[MOST]), (0, 1000));
            assert_eq!(all[MOST + 9], MOST + 8);
        });
    }
}
