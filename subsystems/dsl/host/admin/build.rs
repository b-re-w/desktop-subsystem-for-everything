//! Gives `dsl-admin` its name, version and icon.

use dsl_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dsl-admin", &names::ADMIN);
}
