//! Whether somebody looks at the guest: a shell is open in it, or a window of one of its apps.
//!
//! When the last of them ends, the guest is told once to let go of what nothing uses. Nothing in
//! it is stopped: its services, containers and jobs go on. An open shell counts although nothing
//! is typed in it.
//!
//! The guest keeps what was used since it was last told, so that the next command of a script finds
//! its files. It is told again when the host says that its user left or came back while nobody looks
//! at the guest: what the last program used, and nothing since, goes then at the latest.
//!
//! All of this follows what the shells, the compositors and the host say; nothing here waits or
//! asks.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dsl_windows_protocol::types::envelope::Body;

use crate::windows::guests::{GuestEvent, Hears};

#[derive(Default)]
struct Now {
    shells: usize,
    /// Each window, by its compositor's connection and its number there.
    windows: BTreeSet<(u32, i32)>,
    /// Whether the host's user is away, as the host said last.
    is_away: bool,
}

impl Now {
    fn is_looked_at(&self) -> bool {
        self.shells != 0 || !self.windows.is_empty()
    }
}

/// Who looks at the guest.
pub struct Looking {
    now: Mutex<Now>,
    nobody: Box<dyn Fn() + Send + Sync>,
}

impl Looking {
    /// `nobody` is called each time the last one that looked is gone.
    pub fn new(nobody: impl Fn() + Send + Sync + 'static) -> Looking {
        Looking {
            now: Mutex::default(),
            nobody: Box::new(nobody),
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Now)) {
        let is_over = {
            let mut now = self.now();
            let before = now.is_looked_at();
            change(&mut now);
            before && !now.is_looked_at()
        };
        // Whoever comes to look meanwhile does not wait for this.
        if is_over {
            (self.nobody)();
        }
    }

    /// Somebody asks for a shell, which counts until what this gives is dropped, however it ends.
    pub fn shell(&self) -> OpenShell<'_> {
        self.change(|now| now.shells += 1);
        OpenShell(self)
    }

    /// The host says whether its user is away, first as it is and then each time that changes.
    pub fn host_is_idle(&self, is_away: bool) {
        let tells = {
            let mut now = self.now();
            std::mem::replace(&mut now.is_away, is_away) != is_away && !now.is_looked_at()
        };
        if tells {
            (self.nobody)();
        }
    }

    fn hear(&self, event: &GuestEvent) {
        match event {
            GuestEvent::Said(guest, Body::WindowUpdated(told)) => {
                if let Some(window) = &told.window {
                    self.change(|now| {
                        now.windows.insert((*guest, window.task_id));
                    });
                }
            }
            GuestEvent::Said(guest, Body::WindowRemoved(gone)) => {
                self.change(|now| {
                    now.windows.remove(&(*guest, gone.task_id));
                });
            }
            // Its windows went with it.
            GuestEvent::Gone(guest) => {
                self.change(|now| now.windows.retain(|(of, _)| of != guest));
            }
            _ => {}
        }
    }
}

/// A shell that is open.
pub struct OpenShell<'a>(&'a Looking);

impl Drop for OpenShell<'_> {
    fn drop(&mut self) {
        self.0.change(|now| now.shells -= 1);
    }
}

/// Counts the windows the compositors tell of on their way to who shows them.
pub struct Counted<H> {
    pub looking: Arc<Looking>,
    pub shows: H,
}

impl<H: Hears> Hears for Counted<H> {
    fn hear(&self, event: GuestEvent) {
        self.looking.hear(&event);
        self.shows.hear(event);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use dsl_windows_protocol::types::WindowUpdated;
    use dsx_protocol::control::{TaskRemoved, TaskUpdated};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Counts how often the guest was asked.
    pub fn counting() -> (Arc<Looking>, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let counts = Arc::clone(&asked);
        let looking = Looking::new(move || {
            counts.fetch_add(1, Ordering::SeqCst);
        });
        (Arc::new(looking), asked)
    }

    struct Shows(Mutex<Vec<String>>);

    impl Hears for Shows {
        fn hear(&self, event: GuestEvent) {
            self.0.lock().unwrap().push(format!("{event:?}"));
        }
    }

    fn shown(looking: &Arc<Looking>) -> Counted<Shows> {
        Counted {
            looking: Arc::clone(looking),
            shows: Shows(Mutex::default()),
        }
    }

    fn updated(guest: u32, task_id: i32) -> GuestEvent {
        let window = Some(TaskUpdated {
            task_id,
            ..TaskUpdated::default()
        });
        GuestEvent::Said(
            guest,
            Body::WindowUpdated(WindowUpdated {
                window,
                ..WindowUpdated::default()
            }),
        )
    }

    fn removed(guest: u32, task_id: i32) -> GuestEvent {
        GuestEvent::Said(guest, Body::WindowRemoved(TaskRemoved { task_id }))
    }

    #[test]
    fn l_nfr1_the_last_shells_end_asks_once_when_no_window_is_open() {
        let (looking, asked) = counting();
        let (first, second) = (looking.shell(), looking.shell());
        drop(first);
        assert_eq!(asked.load(Ordering::SeqCst), 0, "another shell is open");
        drop(second);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // Each time somebody looked, and never without.
        shown(&looking).hear(GuestEvent::Gone(1));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        drop(looking.shell());
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn l_nfr1_a_window_keeps_the_guest_looked_at_and_the_last_ones_end_asks_once() {
        let (looking, asked) = counting();
        let windows = shown(&looking);
        let shell = looking.shell();
        // Two distributions number their windows alike.
        windows.hear(updated(1, 1));
        windows.hear(updated(2, 1));
        // It moved, or has another title.
        windows.hear(updated(1, 1));
        drop(shell);
        windows.hear(removed(1, 1));
        assert_eq!(asked.load(Ordering::SeqCst), 0, "a window is open");
        windows.hear(removed(2, 1));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        windows.hear(removed(2, 1));
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        // Whoever shows the windows hears all of it.
        assert_eq!(windows.shows.0.lock().unwrap().len(), 6);
    }

    #[test]
    fn l_nfr1_the_host_becoming_idle_asks_again_when_nobody_looks() {
        let (looking, asked) = counting();
        // How it is as the guest starts is no change.
        looking.host_is_idle(false);
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        looking.host_is_idle(true);
        looking.host_is_idle(true);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        looking.host_is_idle(false);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        let shell = looking.shell();
        looking.host_is_idle(true);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "a shell is open");
        drop(shell);
        assert_eq!(asked.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn l_nfr1_the_windows_of_a_compositor_that_ended_are_gone() {
        let (looking, asked) = counting();
        let windows = shown(&looking);
        for event in [updated(1, 1), updated(1, 2), updated(2, 1)] {
            windows.hear(event);
        }
        windows.hear(GuestEvent::Gone(1));
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        windows.hear(GuestEvent::Gone(2));
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        // A shell that is open when they go keeps it from being asked.
        windows.hear(updated(3, 1));
        let shell = looking.shell();
        windows.hear(GuestEvent::Gone(3));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        drop(shell);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }
}
