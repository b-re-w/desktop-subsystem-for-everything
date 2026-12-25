//! Gives the program its name, version and icon.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    dsw_exe_resources::embed("dsw-helper", &dsw_exe_resources::names::HELPER);
}
