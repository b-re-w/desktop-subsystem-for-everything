// SPDX-License-Identifier: GPL-2.0-only OR Apache-2.0
//! What a guest process on Linux needs of its host process's registers on an x86-64 processor.

/// Has the programs that this thread starts next look for room from the lower addresses up.
///
/// Android gives a program's memory room from an address down that it chooses at random, up to 16 TiB below the last.
/// The host's pages of a guest process may be above that, and everything else is taken. What the host then finds first
/// is the hole between the lowest address of its memory manager (32 KiB) and that of SELinux (64 KiB), which SELinux
/// refuses. The other way it begins far above that, and finds the host's pages. A Linux host has no such hole.
#[cfg(target_os = "android")]
pub(crate) fn before_program() -> std::io::Result<()> {
    // SAFETY: a plain value. It changes nothing for the programs that run.
    match unsafe { libc::personality(libc::ADDR_COMPAT_LAYOUT as _) } {
        -1 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// A new process has the registers this one has: nothing is left to do before its program.
#[cfg(target_os = "linux")]
pub(crate) fn before_program() -> std::io::Result<()> {
    Ok(())
}
