//! DSG's kernel as a program of this computer: it enters the kernel's image and runs each process
//! of the guest as `dsg-process`. DSG's service (`dsg-hostd`) starts it, and says with what.

use dsx_process::programs::{kernel, Kernel};

fn main() {
    kernel(&Kernel {
        name: "dsg-kernel",
        // The release this program belongs to, which the installer's build sets.
        version: option_env!("DSG_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")),
        guest_program: "dsg-process",
    })
}
