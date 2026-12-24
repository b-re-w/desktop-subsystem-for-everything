//! Writes the exported functions from the definition of the calls.

use dsl_cuda_calls::{generate::Table, NVML};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libnvidia-ml.so.1");
    }
    let table = Table::parse(NVML).expect("the definition of the calls");
    let out = std::env::var_os("OUT_DIR").expect("cargo says where");
    std::fs::write(std::path::Path::new(&out).join("calls.rs"), table.guest())
        .expect("the generated file");
}
