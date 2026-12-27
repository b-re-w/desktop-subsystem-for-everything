//! Gives the programs their names, version and icon.

use dsw_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dsw", &names::COMMAND);
    embed("dsw-open", &names::OPENER);
}
