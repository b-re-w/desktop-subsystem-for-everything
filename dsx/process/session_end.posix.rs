//! The host asks a subsystem's service to end: the user signs out, the computer shuts down, or the service
//! manager stops it. Linux and macOS send `SIGTERM`, and wait for the service to end. What the service
//! started is ended by force once it did, so it has its guest end first.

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

#[cfg(test)]
mod tests {
    /// Has this test's own program be the service: a signal is a whole process's.
    #[test]
    fn x_fr7_a_service_ends_in_its_own_way_when_the_host_asks() {
        const ASKED: &str = "DSX_TEST_SESSION_END";
        if std::env::var_os(ASKED).is_some() {
            super::listen(|| std::process::exit(7));
            println!("ready");
            loop {
                std::thread::park();
            }
        }
        use std::io::BufRead;
        let mut service = std::process::Command::new(std::env::current_exe().unwrap())
            // One thread of tests is the program's first, as the one is that a service calls this on.
            .args(["--nocapture", "--exact", "--test-threads=1"])
            .arg("session_end::tests::x_fr7_a_service_ends_in_its_own_way_when_the_host_asks")
            .env(ASKED, "1")
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let said = std::io::BufReader::new(service.stdout.take().unwrap());
        let ready = said.lines().any(|line| line.unwrap().ends_with("ready"));
        assert!(ready, "the service did not begin");
        // SAFETY: a signal to a child that was not waited for, so the number is still its own.
        unsafe { libc::kill(service.id() as libc::pid_t, libc::SIGTERM) };
        assert_eq!(service.wait().unwrap().code(), Some(7));
    }
}
