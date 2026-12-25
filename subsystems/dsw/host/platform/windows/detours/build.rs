//! Compiles Detours from the source `fetch.ps1` put into `.scratch/detours`, and `src/put_in.cpp`
//! with it.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/put_in.cpp");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../../..");
    let source = root.join(".scratch/detours/src");
    println!("cargo:rerun-if-changed={}", source.display());
    if !source.join("detours.h").exists() {
        panic!(
            "the source of Detours is not in {}: run subsystems/dsw/host/platform/windows/detours/fetch.ps1",
            source.display()
        );
    }
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .define("WIN32_LEAN_AND_MEAN", None)
        .define("_WIN32_WINNT", "0x0A00")
        .flag_if_supported("/Zc:threadSafeInit-")
        .flag_if_supported("/Gy")
        .include(&source)
        .warnings(false)
        .file("src/put_in.cpp");
    for file in [
        "creatwth",
        "detours",
        "disasm",
        "disolarm",
        "disolarm64",
        "disolia64",
        "disolx64",
        "disolx86",
        "image",
        "modules",
    ] {
        build.file(source.join(format!("{file}.cpp")));
    }
    build.compile("detours");
}
