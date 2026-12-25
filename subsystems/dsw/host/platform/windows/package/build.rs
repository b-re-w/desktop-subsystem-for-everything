//! Gives the program its name, version and icon.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    dsw_exe_resources::embed("dsw-package", &dsw_exe_resources::names::PACKAGES);
}
