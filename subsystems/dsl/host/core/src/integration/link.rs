//! The places of the host the guest's programs and the entries of the start menu connect to. A
//! state has places of its own, so a test's service and the user's are apart.

use std::io;
use std::path::Path;

/// The name of the place where an entry asks for its app.
pub const ENTRIES: &str = "entries";

/// A number for `text` that stays the same from one build to the next (FNV-1a).
pub fn number(text: &[u8]) -> u64 {
    text.iter().fold(0xcbf2_9ce4_8422_2325, |number, byte| {
        (number ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The place `name` of the service that keeps its state in `state`: a pipe on Windows, a socket
/// elsewhere. Those the guest connects to are in a folder of their own, which the container of
/// the guest's kernel is let into; where an entry asks is not in it.
pub fn place(state: &Path, name: &str) -> String {
    if cfg!(windows) {
        let state = state.to_string_lossy().to_lowercase();
        format!(r"\\.\pipe\dsl-{:016x}-{name}", number(state.as_bytes()))
    } else {
        let run = state.join("run");
        let folder = if name == ENTRIES {
            run
        } else {
            run.join("guest")
        };
        folder.join(name).display().to_string()
    }
}

/// Makes the folder a socket's place is in, which only the user may look into.
pub(super) fn make_folder(place: &str) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(folder) = Path::new(place).parent() {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(folder)?;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
    }
    let _ = place;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr5_each_state_has_places_of_its_own() {
        let one = place(Path::new("one"), ENTRIES);
        assert_ne!(one, place(Path::new("two"), ENTRIES));
        assert_ne!(one, place(Path::new("one"), "player"));
        // The container is let into the folder of the one, where the other is not.
        let folder = |place: &str| Path::new(place).parent().map(Path::to_owned);
        if cfg!(unix) {
            assert_ne!(folder(&one), folder(&place(Path::new("one"), "player")));
        }
        assert_eq!(number(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
