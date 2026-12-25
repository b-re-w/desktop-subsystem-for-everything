//! What the guest's kernel starts in place of a program of Windows (`src/run.linux.rs`).

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    dsl_run::run::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("dsl-run is a program of the guest's");
}
