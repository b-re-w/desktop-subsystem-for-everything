//! `$XDG_DATA_HOME/dsg`, or `~/.local/share/dsg`, with the service's sockets in it.

use std::ffi::OsString;
use std::fs::Permissions;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub fn state() -> Option<PathBuf> {
    within(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
}

/// The desktop's rule for the first is that one which is no whole path counts as none. Every terminal
/// would have a state of its own otherwise, by the folder it is in.
fn within(data: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    data.map(PathBuf::from)
        .filter(|data| data.is_absolute())
        .or_else(|| home.map(|home| PathBuf::from(home).join(".local/share")))
        .map(|data| data.join("dsg"))
}

pub fn place(state: &Path, name: &str) -> String {
    state.join("run").join(name).display().to_string()
}

pub fn forget(state: &Path, place: &str) {
    let Ok(there) = std::fs::read_dir(state.join("run")) else {
        return;
    };
    for file in there.flatten() {
        let guests = file.file_name().to_string_lossy().starts_with(super::GUEST);
        if guests && file.path() != Path::new(place) {
            // Its service may do the same just now.
            let _ = std::fs::remove_file(file.path());
        }
    }
}

pub fn make_folders(state: &Path) -> io::Result<()> {
    std::fs::create_dir_all(state.join("run"))?;
    std::fs::set_permissions(state, Permissions::from_mode(0o700))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr7_the_state_is_in_one_folder_whatever_folder_a_terminal_is_in() {
        let given =
            |data: Option<&str>, home: &str| within(data.map(OsString::from), Some(home.into()));
        let own = Some(PathBuf::from("/home/ana/.local/share/dsg"));
        assert_eq!(given(None, "/home/ana"), own);
        assert_eq!(given(Some(""), "/home/ana"), own);
        assert_eq!(given(Some("data"), "/home/ana"), own);
        assert_eq!(given(Some("/data"), "/home/ana"), Some("/data/dsg".into()));
        assert_eq!(within(None, None), None);
    }
}
