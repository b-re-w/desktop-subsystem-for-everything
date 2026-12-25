//! `dsl-init`: DSL's first program in the guest, the kernel's `/init`.
//!
//! It puts each installed distribution's file systems together and starts it in namespaces of its
//! own (mounts, process numbers, host name, System V objects, cgroups), with that
//! distribution's systemd as the first process there. The publisher's files are never written:
//! what changes goes to a disk of the user's, and the units and files DSL adds
//! (`host/core/src/units.rs`, and those of DSL's parts in [`parts`]) are in memory.
//!
//! The kernel also runs it as `/sbin/poweroff` when the host presses the power button: it then
//! tells the first process, which has every distribution's systemd stop.

#[path = "../../../host/core/src/units.rs"]
#[allow(dead_code)]
mod units;

#[path = "../../cuda/additions.rs"]
mod cuda;
#[path = "../../../host/cuda/src/driver.rs"]
#[allow(dead_code)]
mod driver;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod jobs;
mod parts;

#[cfg(target_os = "linux")]
#[path = "distribution.linux.rs"]
mod distribution;
#[cfg(target_os = "linux")]
#[path = "init.linux.rs"]
mod init;
#[cfg(target_os = "linux")]
#[path = "programs.linux.rs"]
mod programs;
#[cfg(target_os = "linux")]
#[path = "services.linux.rs"]
mod services;
#[cfg(target_os = "linux")]
#[path = "shell.linux.rs"]
mod shell;
#[cfg(target_os = "linux")]
#[path = "sys.linux.rs"]
mod sys;

#[cfg(target_os = "linux")]
fn main() {
    match std::env::args().next() {
        Some(name) if name.ends_with("/poweroff") => init::power_off(),
        _ => init::main(),
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    let _ = parts::additions;
    eprintln!("dsl-init is the first program of DSL's Linux guest, and runs only there");
    std::process::exit(1);
}
