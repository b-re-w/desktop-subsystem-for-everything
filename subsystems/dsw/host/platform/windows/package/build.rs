//! Gives the program its name, version and icon, and says which version of the system it knows.

fn main() {
    const MANIFEST: &str = "dsw-package.manifest";
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={MANIFEST}");
    dsw_exe_resources::embed("dsw-package", &dsw_exe_resources::names::PACKAGES);
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{folder}\\{MANIFEST}");
    }
}
