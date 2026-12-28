//! Gives the two programs their names, version and icon.

use dsw_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dswservice", &names::SERVICE);
    embed("dswagent", &names::AGENT);
}
