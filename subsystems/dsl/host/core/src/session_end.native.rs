//! Linux and macOS send `SIGTERM`, and wait for the service to end.

/// Calls `end` when the host asks this process to end. Called before the process starts another
/// thread, which would otherwise be ended by the signal.
pub fn listen(end: impl Fn() + Send + 'static) {
    // SAFETY: plain data, which the calls fill; a signal that is only waited for.
    let asked = unsafe {
        let mut asked: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut asked);
        libc::sigaddset(&mut asked, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &asked, std::ptr::null_mut());
        asked
    };
    std::thread::spawn(move || {
        let mut signal = 0;
        // SAFETY: the set made above, and room for a number.
        while unsafe { libc::sigwait(&asked, &mut signal) } == 0 {
            end();
        }
    });
}
