//! Gives DSG's programs their names, versions and icons.

use dsg_exe_resources::{embed, names};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed("dsg", &names::COMMAND);
    embed("dsg-hostd", &names::SERVICE);
}
