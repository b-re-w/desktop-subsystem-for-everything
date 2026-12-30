//! The kernel's calls, for what has no C library.

/// The folder a name begins in that does not begin with `/`: the program's own (`AT_FDCWD`).
pub const HERE: usize = -100isize as usize;

/// # Safety
///
/// As the kernel's call `number` asks.
#[cfg(target_arch = "x86_64")]
pub unsafe fn call(number: usize, given: [usize; 6]) -> isize {
    let result;
    // SAFETY: the caller's contract. The kernel changes these two others.
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") number as isize => result,
            in("rdi") given[0], in("rsi") given[1], in("rdx") given[2],
            in("r10") given[3], in("r8") given[4], in("r9") given[5],
            lateout("rcx") _, lateout("r11") _,
            options(nostack),
        );
    }
    result
}

/// # Safety
///
/// As the kernel's call `number` asks.
#[cfg(target_arch = "aarch64")]
pub unsafe fn call(number: usize, given: [usize; 6]) -> isize {
    let result;
    // SAFETY: the caller's contract.
    unsafe {
        core::arch::asm!(
            "svc 0",
            in("x8") number,
            inlateout("x0") given[0] as isize => result,
            in("x1") given[1], in("x2") given[2], in("x3") given[3],
            in("x4") given[4], in("x5") given[5],
            options(nostack),
        );
    }
    result
}
