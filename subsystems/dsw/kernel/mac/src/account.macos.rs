//! What this program may do to a process of another account.

use std::io::Error;

extern "C" {
    static mach_task_self_: u32;
    fn task_for_pid(own: u32, pid: libc::pid_t, task: *mut u32) -> i32;
}

pub fn main(pid: libc::pid_t) {
    let refused = |what: &str, answer: i32| {
        let error = Error::last_os_error();
        println!("{what}: {answer}, {error}");
        assert_eq!(answer, -1, "{what} was allowed");
        assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{what}");
    };
    // SAFETY: plain numbers.
    unsafe {
        refused("SIGSTOP", libc::kill(pid, libc::SIGSTOP));
        refused("SIGTERM", libc::kill(pid, libc::SIGTERM));
        refused("SIGKILL", libc::kill(pid, libc::SIGKILL));
        let answer = libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, 20);
        let error = Error::last_os_error();
        println!("a lower priority: {answer}, {error}");
        assert_eq!(answer, -1, "a lower priority was allowed");
    }
    let mut task = 0;
    // SAFETY: room for one name of a port.
    let answer = unsafe { task_for_pid(mach_task_self_, pid, &mut task) };
    println!("its task's port: {answer}");
    assert_ne!(answer, 0, "its task's port was given");
}
