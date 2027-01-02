//! The program of the kernel's process, as a user has it start a system: a kernel of our own that is installed in a folder,
//! with its symbols beside it.

#![cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]

use dsw_nt::testing::system::{install, starts, together};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// A folder of the test `name`, with a system whose kernel has the code `code`, and where its symbols are.
fn installed(name: &str, code: Vec<u8>) -> (PathBuf, PathBuf) {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&folder);
    let symbols = install(&folder, code).unwrap();
    (folder, symbols)
}

/// Runs the program to its end.
fn kernel(system: &Path, words: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dsw-kernel"));
    command.args(["--memory", "64", "--system"]).arg(system);
    command.args(words).stdin(Stdio::null()).output().unwrap()
}

/// What it said, and what went wrong.
fn said(ran: &Output) -> (String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&ran.stdout), text(&ran.stderr))
}

#[test]
#[ignore = "needs a hypervisor of the host's"]
fn w_fr1_the_program_starts_the_kernel_of_an_installed_system() {
    let (system, symbols) = installed("starts", starts());
    let ran = kernel(&system, &["--symbols", symbols.to_str().unwrap()]);
    let (out, wrong) = said(&ran);
    // The kernel found all that it was handed, or it would say the number of what it did not.
    assert!(out.contains("returned 0x64\n"), "{out}\n{wrong}");
    assert!(ran.status.success(), "{wrong}");
    // Two of them are that port which no device is at, and the one that ends it.
    assert!(out.contains(" 2 for a port"), "{out}");

    let ran = kernel(&system, &["--call", "hal.dll", "Twice", "21"]);
    let (out, wrong) = said(&ran);
    assert!(out.contains("returned 0x2a\n"), "{out}\n{wrong}");
}

#[test]
#[ignore = "needs a hypervisor of the host's"]
fn x_fr15_the_program_gives_a_system_several_processors() {
    let (system, symbols) = installed("together", together());
    let symbols = symbols.to_str().unwrap();
    let words = ["--symbols", symbols, "--processors", "4", "--for", "60"];
    let (out, wrong) = said(&kernel(&system, &words));
    // All four began, and each was interrupted by another one.
    assert!(out.contains("returned 0xf00000004\n"), "{out}\n{wrong}");
    // Where the time went is told at the end.
    assert!(out.contains("its processors ran "), "{out}");
}

#[test]
#[ignore = "needs a hypervisor of the host's"]
fn w_fr1_a_kernel_that_goes_on_is_looked_at_and_ended_when_its_time_is_over() {
    // `jmp` to itself.
    let (system, symbols) = installed("goes-on", vec![0xEB, 0xFE]);
    let begun = Instant::now();
    let ran = kernel(
        &system,
        &["--symbols", symbols.to_str().unwrap(), "--for", "1"],
    );
    let (out, wrong) = said(&ran);
    assert!(begun.elapsed() >= Duration::from_secs(1));
    let looks = out.lines().filter(|line| line.starts_with("at ntoskrnl"));
    assert_eq!(looks.count(), 9, "{out}\n{wrong}");
    assert!(!ran.status.success());
    assert!(wrong.contains("the kernel stopped at ntoskrnl"), "{wrong}");
    assert!(wrong.contains("it was asked to"), "{wrong}");
}
