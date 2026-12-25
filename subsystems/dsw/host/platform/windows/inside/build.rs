//! Exports the function that the import table of each program of the sandbox names, by the number 1.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // On x86 the compiler writes the size of the arguments into the name.
        let name = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("x86") => "=_InEveryProgram@0",
            _ => "",
        };
        println!("cargo:rustc-cdylib-link-arg=/EXPORT:InEveryProgram{name},@1");
    }
}
