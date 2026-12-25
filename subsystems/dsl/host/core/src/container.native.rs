//! Linux and macOS keep the containers of two users apart themselves.

/// The name of this user's container.
pub fn name() -> std::io::Result<String> {
    Ok("dsl".to_owned())
}
