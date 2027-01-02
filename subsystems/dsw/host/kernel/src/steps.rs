//! When each step of a start was there, for whoever wants to know where its time goes: how long after the kernel began, and
//! how long the guest's processors had run until then. Where the two are far apart the guest waited, and where they are
//! close it had something to do.
//!
//! Nothing is asked for a step of its own: each is something that is told here anyway.

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use dsx_syscall::bare::Stopper;

/// The start that goes on.
static BEGAN: Mutex<Option<(Instant, Stopper)>> = Mutex::new(None);

/// The kernel begins, and with it the time that is told from here on.
pub fn begins(stopper: &Stopper) {
    let mut began = BEGAN.lock().unwrap_or_else(PoisonError::into_inner);
    *began = Some((Instant::now(), stopper.clone()));
}

/// Says that `what` is there now.
pub fn came(what: &str) {
    let began = BEGAN.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let Some((begun, stopper)) = began else {
        return println!("{what}");
    };
    let now = begun.elapsed().as_secs_f64();
    match stopper.ran() {
        Some(ran) => println!("[{now:.3} s, ran {:.3} s] {what}", ran.as_secs_f64()),
        None => println!("[{now:.3} s] {what}"),
    }
}
