//! Linux and macOS: a file the package makes before it touches DSL's, and removes at its end
//! (`host/packaging/unix/every-user.sh`).

use std::path::Path;

/// In the folder that is empty after a restart, so a package that was cut off keeps nobody from
/// DSL for longer than that.
const HELD: &str = "/var/run/dsl-updating";

pub fn is_held() -> bool {
    Path::new(HELD).exists()
}
