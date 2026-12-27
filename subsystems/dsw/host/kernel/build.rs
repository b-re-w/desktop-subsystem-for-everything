//! Gives the program its name, version and icon.

use dsw_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dsw-kernel", &names::KERNEL);
}
