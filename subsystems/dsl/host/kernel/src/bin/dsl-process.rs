//! The host process of one process of a distribution, which `dsl-kernel` starts.

dsx_process::guest_heap!();

fn main() {
    std::process::exit(dsx_process::programs::guest());
}
