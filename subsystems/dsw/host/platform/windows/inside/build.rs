//! Exports the function Detours finds by the number 1: it is in the import table of each program
//! of the sandbox, and `rundll32.exe` runs it to change a program of the other word size.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // On x86 the compiler writes the size of the arguments into the name.
        let name = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("x86") => "=_DetourFinishHelperProcess@16",
            _ => "",
        };
        println!("cargo:rustc-cdylib-link-arg=/EXPORT:DetourFinishHelperProcess{name},@1");
    }
}
