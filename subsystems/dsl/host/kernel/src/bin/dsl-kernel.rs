//! The distributions' kernel as a program of this computer: it enters the kernel's image and runs
//! each process of the distributions as `dsl-process`.

fn main() {
    dsx_process::programs::kernel(&dsx_process::programs::Kernel {
        name: "dsl-kernel",
        // The release this program belongs to, which the installer's build sets.
        version: option_env!("DSL_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")),
        guest_program: "dsl-process",
    })
}
