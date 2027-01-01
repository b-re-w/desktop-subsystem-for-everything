//! Names what Windows looks for in the library. On a 32-bit processor a function of Windows' own kind has more in its name
//! than that, so it is given the plain one as well.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let of = |name: &str| std::env::var(name).unwrap_or_default();
    if of("CARGO_CFG_TARGET_ARCH") == "x86" && of("CARGO_CFG_TARGET_ENV") == "msvc" {
        for (name, own) in [
            ("DllGetClassObject", "_DllGetClassObject@12"),
            ("DllCanUnloadNow", "_DllCanUnloadNow@0"),
        ] {
            println!("cargo:rustc-cdylib-link-arg=/EXPORT:{name}={own}");
        }
    }
}
