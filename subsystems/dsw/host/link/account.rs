//! What the account of the guest's apps is called: the user's choice, which is kept in DSW's folder.

use std::io::ErrorKind;
use std::path::PathBuf;

use dsw_guest_windows::account::{is_name, LONGEST};

fn file() -> Result<PathBuf, String> {
    Ok(dsw_system::kept::folder()?.join("account"))
}

/// The name. `None` before the user chose one.
pub fn chosen() -> Result<Option<String>, String> {
    let file = file()?;
    match std::fs::read_to_string(&file) {
        Ok(name) => match is_name(name.trim()) {
            true => Ok(Some(name.trim().to_owned())),
            false => Err(format!("{} has no name for an account", file.display())),
        },
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
        Err(why) => Err(format!("reading {}: {why}", file.display())),
    }
}

/// Calls it `name` from the guest's next start on.
pub fn choose(name: &str) -> Result<(), String> {
    if !is_name(name) {
        return Err(format!(
            "an account cannot be called {name:?}: a name has up to {LONGEST} letters, no dot at its end, and none of \
             \" / \\ [ ] : ; | = , + * ? < > @"
        ));
    }
    let file = file()?;
    let failed = |why| format!("writing {}: {why}", file.display());
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    std::fs::write(&file, name).map_err(failed)
}
