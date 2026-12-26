//! The host process of one process of the guest, which `dsg-kernel` starts.

dsx_process::guest_heap!();

fn main() {
    std::process::exit(dsx_process::programs::guest());
}
