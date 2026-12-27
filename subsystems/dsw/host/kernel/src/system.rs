//! Whose files the guest's system is started from, when no folder of one is named.

use dsw_nt::linked::Files;
use dsw_system::own::Own;
use dsw_system::source::{choose, Source};

/// The files, and what they are in words.
pub fn files() -> Result<(Box<dyn Files>, String), String> {
    match choose(&dsw_system::facts())? {
        Source::Host { folder, release } => {
            let said = format!(
                "this computer's own files in {}: {} (build {})",
                folder.display(),
                release.name,
                release.build
            );
            Ok((Box::new(Own { folder, release }), said))
        }
        Source::Image { why } => Err(format!("an image of the system is needed: {why}")),
    }
}
