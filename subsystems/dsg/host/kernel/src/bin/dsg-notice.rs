//! What Windows starts before it lets a process of the guest be ended by another program: the process finishes
//! what it does for the kernel first (`dsx_process::told_ends`).
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    dsx_process::programs::notice();
}
