//! What the actions leave for each other and for DSL's programs in the computer's registry. The
//! keys are gone once Windows starts again, so an installation the computer's end cut off keeps
//! nobody from using DSL.

use dsl_host_core::updating::{HELD, KEY};
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_OPTION_NON_VOLATILE, REG_OPTION_VOLATILE,
};

use crate::registry::Key;

/// The computer has to start again before DSL runs.
const RESTART: &str = "RestartNeeded";

/// No DSL starts from here on.
pub fn hold() -> Result<(), String> {
    note(HELD)
}

pub fn go_on() -> Result<(), String> {
    forget(HELD)
}

pub fn needs_restart() -> Result<(), String> {
    note(RESTART)
}

pub fn is_restart_needed() -> bool {
    let path = format!(r"{KEY}\{RESTART}");
    matches!(Key::open_to_read(HKEY_LOCAL_MACHINE, &path), Ok(Some(_)))
}

/// Removes all that DSL has in the computer's registry, once a removal is done.
pub fn forget_all() -> Result<(), String> {
    let all = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE")?.ok_or("the registry has no SOFTWARE")?;
    let own = KEY.trim_start_matches(r"SOFTWARE\");
    all.remove_tree(own)?;
    // The publisher's key, which its other programs may have theirs in.
    if let Some((publisher, _)) = own.rsplit_once('\\') {
        all.remove_empty(publisher);
    }
    Ok(())
}

fn note(name: &str) -> Result<(), String> {
    let own = Key::make(HKEY_LOCAL_MACHINE, KEY, REG_OPTION_NON_VOLATILE)?;
    Key::make(own.handle(), name, REG_OPTION_VOLATILE).map(drop)
}

fn forget(name: &str) -> Result<(), String> {
    match Key::open(HKEY_LOCAL_MACHINE, KEY)? {
        Some(own) => own.remove_tree(name),
        None => Ok(()),
    }
}
