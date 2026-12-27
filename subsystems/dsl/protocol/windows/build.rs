//! Generates the messages of `windows.proto`, and the hash of the definition both ends compare
//! when they connect. The control protocol's own messages are the shared core's generated ones.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let core = here.join("../../../../dsx/protocol");
    let definition = here.join("windows.proto");
    let control = core.join("control.proto");
    println!("cargo:rerun-if-changed={}", definition.display());
    println!("cargo:rerun-if-changed={}", control.display());

    let files = protox::compile(["windows.proto"], [&here, &core])?;
    prost_build::Config::new()
        .extern_path(".dsa.control.v1", "::dsx_protocol::control")
        .bytes([
            ".dsl.windows.v1.ClipData.data",
            ".dsl.windows.v1.CursorImage.rgba",
        ])
        // Few windows are one, and every message would be as long as if all were.
        .boxed(".dsl.windows.v1.WindowUpdated.popup")
        .compile_fds(files)?;

    let both = format!(
        "{}\n{}",
        std::fs::read_to_string(&definition)?,
        std::fs::read_to_string(&control)?
    );
    let hash = dsx_protocol_schema::schema_hash(&both);
    std::fs::write(
        PathBuf::from(std::env::var("OUT_DIR")?).join("schema.rs"),
        format!(
            "/// The hash of the definition this build was generated from.\n\
             pub const SCHEMA_HASH: [u8; 32] = {hash:?};\n"
        ),
    )?;
    Ok(())
}
