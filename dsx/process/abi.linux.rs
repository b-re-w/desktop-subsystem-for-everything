//! Numbers of Linux's own interface that not every C library of a Linux host names: Android's `libc` crate lacks some
//! that glibc's has. They are the kernel's (`linux/mman.h`, `linux/ptrace.h`, `linux/sched.h`, `asm/unistd.h`), and the
//! same whoever made the C library.

use libc::{c_int, c_long};

pub(crate) const MREMAP_MAYMOVE: c_int = 1;
pub(crate) const MREMAP_FIXED: c_int = 2;
pub(crate) const MREMAP_DONTUNMAP: c_int = 4;
pub(crate) const MAP_FIXED_NOREPLACE: c_int = 0x10_0000;
pub(crate) const PTRACE_SEIZE: c_int = 0x4206;
pub(crate) const PTRACE_INTERRUPT: c_int = 0x4207;
pub(crate) const SCHED_OTHER: c_int = 0;

/// The calls by number: x86-64's, then ARM64's.
const fn call(x86_64: c_long, arm64: c_long) -> c_long {
    if cfg!(target_arch = "x86_64") {
        x86_64
    } else {
        arm64
    }
}
pub(crate) const SYS_FSTAT: c_long = call(5, 80);
pub(crate) const SYS_NEWFSTATAT: c_long = call(262, 79);
pub(crate) const SYS_STATFS: c_long = call(137, 43);
pub(crate) const SYS_FSTATFS: c_long = call(138, 44);
pub(crate) const SYS_RSEQ: c_long = call(334, 293);

/// Where the C library keeps this thread's last error number.
pub(crate) fn errno() -> *mut c_int {
    // SAFETY: it takes nothing, and gives the place of this thread's number.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::__errno_location()
    }
    // SAFETY: as above.
    #[cfg(target_os = "android")]
    unsafe {
        libc::__errno()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// glibc's names are the same numbers, on the processor that the test runs on.
    #[test]
    fn x_fr4_the_numbers_of_linuxs_interface_are_the_hosts() {
        assert_eq!(
            [
                MREMAP_MAYMOVE,
                MREMAP_FIXED,
                MREMAP_DONTUNMAP,
                MAP_FIXED_NOREPLACE,
                SCHED_OTHER
            ],
            [
                libc::MREMAP_MAYMOVE,
                libc::MREMAP_FIXED,
                libc::MREMAP_DONTUNMAP,
                libc::MAP_FIXED_NOREPLACE,
                libc::SCHED_OTHER
            ]
        );
        assert_eq!(PTRACE_SEIZE as i64, libc::PTRACE_SEIZE as i64);
        assert_eq!(PTRACE_INTERRUPT as i64, libc::PTRACE_INTERRUPT as i64);
        assert_eq!(
            [SYS_FSTAT, SYS_NEWFSTATAT, SYS_STATFS, SYS_FSTATFS, SYS_RSEQ],
            [
                libc::SYS_fstat,
                libc::SYS_newfstatat,
                libc::SYS_statfs,
                libc::SYS_fstatfs,
                libc::SYS_rseq
            ]
        );
    }
}
