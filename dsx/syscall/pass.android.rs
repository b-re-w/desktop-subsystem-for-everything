//! What Android itself stops of the calls that a guest process makes of its host.
//!
//! Every program of an app has a seccomp filter of Android's, from before its first instruction on
//! (bionic's `libc/seccomp`, made from `SYSCALLS.TXT` and the lists beside it). It lets run the calls that
//! Android's C library makes and a few more, and raises SIGSYS for every other. It cannot be taken away,
//! and programs the app starts have it too.
//!
//! The handler of SIGSYS runs with that signal held off, and the host ends a process that raises it then.
//! So the handler never makes one of these: one of the list goes to the guest's kernel
//! ([`super::List::without`]), and one that the guest's kernel has a thread make fails with ENOSYS, as on
//! a host whose kernel is older than the call.

use super::Processor;

/// The calls of [`super::LIST`] and of the handler that Android's filter stops, by number, on every
/// release of Android.
pub(super) fn stopped(processor: Processor) -> &'static [u32] {
    match processor {
        // time(), which Android's C library answers without a call, and the four below.
        Processor::X86_64 => &[201, 449, 454, 455, 456],
        // futex_waitv(), futex_wake(), futex_wait() and futex_requeue().
        Processor::Arm64 => &[449, 454, 455, 456],
    }
}
