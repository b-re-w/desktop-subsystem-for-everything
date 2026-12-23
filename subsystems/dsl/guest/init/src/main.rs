//! `dsl-init`: DSL's first program in the guest, the kernel's `/init`.
//!
//! It mounts what the first namespace needs, then starts each installed distribution in
//! namespaces of its own (mounts, process numbers, host name, System V objects, cgroups), with
//! that distribution's systemd as the first process there. Before systemd starts, it puts DSL's
//! units and files into the distribution (`host/core/src/units.rs`, and those of DSL's parts in
//! [`parts`]) under `/run` and in overlays held in memory, so systemd brings up only what an app
//! needs and the distribution's own files keep the publisher's bytes.

#[path = "../../../host/core/src/units.rs"]
#[allow(dead_code)]
mod units;

mod parts;

#[cfg(target_os = "linux")]
#[path = "init.linux.rs"]
mod init;

#[cfg(target_os = "linux")]
fn main() {
    init::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    let _ = parts::additions;
    eprintln!("dsl-init is the first program of DSL's Linux guest, and runs only there");
    std::process::exit(1);
}
