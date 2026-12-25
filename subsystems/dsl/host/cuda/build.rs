//! Writes the host's side of the calls from their definition, which the guest's side is made of,
//! and gives `dsl-cuda` its name, version and icon.

use dsl_cuda_calls::{generate::Table, CUDA, NVML};
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    dsl_exe_resources::embed("dsl-cuda", &dsl_exe_resources::names::GPU);
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo says where"));
    for (name, definition) in [("cuda.rs", CUDA), ("nvml.rs", NVML)] {
        let table = Table::parse(definition).expect("the definition of the calls");
        std::fs::write(out.join(name), table.host()).expect("the generated file");
    }
}
