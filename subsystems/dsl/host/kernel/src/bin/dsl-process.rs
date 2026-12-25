//! The host process of one process of a distribution, which `dsl-kernel` starts.

fn main() {
    std::process::exit(dsx_process::programs::guest());
}
