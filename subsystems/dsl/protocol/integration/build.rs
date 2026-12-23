//! Generates the messages of `integration.proto`, and the hash of the definition both ends
//! compare when they connect.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let definition = here.join("integration.proto");
    println!("cargo:rerun-if-changed={}", definition.display());

    let files = protox::compile(["integration.proto"], [&here])?;
    prost_build::Config::new().compile_fds(files)?;

    let hash = dsx_protocol_schema::schema_hash(&std::fs::read_to_string(&definition)?);
    std::fs::write(
        PathBuf::from(std::env::var("OUT_DIR")?).join("schema.rs"),
        format!(
            "/// The hash of the definition this build was generated from.\n\
             pub const SCHEMA_HASH: [u8; 32] = {hash:?};\n"
        ),
    )?;
    Ok(())
}
