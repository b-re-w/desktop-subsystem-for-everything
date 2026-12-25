//! The host process of one process of the guest, which `dsg-kernel` starts.

fn main() {
    std::process::exit(dsx_process::programs::guest());
}
