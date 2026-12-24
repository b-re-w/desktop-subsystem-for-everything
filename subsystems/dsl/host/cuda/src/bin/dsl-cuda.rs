//! `dsl-cuda`: has the driver of the host's GPU for one program of the guest. DSL's host service
//! starts it, and nobody else has a use for it.

#[cfg(windows)]
fn main() {
    dsl_host_cuda::worker::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dsl-cuda: programs of the guest use this host's driver themselves");
    std::process::exit(1);
}
