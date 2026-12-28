//! Gives the two programs their names, version and icon.

use dsw_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dswagent", &names::AGENT);
}
