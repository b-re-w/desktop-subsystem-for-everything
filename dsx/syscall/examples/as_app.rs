//! Runs a program as Android runs one of an app's, as far as the kernel of any Linux host can: under the seccomp
//! filter of an app. For trying the programs of a guest without a device of Android's.
//!
//! `as_app <program> [<argument>...]`

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[path = "../tests/app/mod.rs"]
mod app;

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn main() {
    use dsx_syscall::pass::{install_now, Processor};
    use std::os::unix::process::CommandExt;

    let mut given = std::env::args_os().skip(1);
    let Some(program) = given.next() else {
        eprintln!("usage: as_app <program> [<argument>...]");
        std::process::exit(2);
    };
    let filter = app::filter(Processor::this().expect("the processor this is built for"));
    let mut command = std::process::Command::new(program);
    command.args(given);
    if let Err(why) = install_now(&filter, false) {
        eprintln!("as_app: the filter was refused: {why:?}");
        std::process::exit(2);
    }
    eprintln!("as_app: {}", command.exec());
    std::process::exit(2);
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
fn main() {}
