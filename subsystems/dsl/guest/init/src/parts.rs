//! The one place where DSL's parts join the guest.
//!
//! A part (`windows`, `integration`, `cuda`) adds the units and files it needs in every
//! distribution here, as [`Addition`]s. Its programs are in the guest's first files, under
//! `/dsl/<part>/`, which every distribution sees at `/run/dsl/parts/<part>/`: a unit names them
//! there. Nothing is written to a distribution's own disk.

use crate::units::{Addition, Scope};

#[path = "../../compositor/src/units.rs"]
mod windows;

/// What every part adds to every distribution, in the order the parts start.
pub fn additions() -> Vec<Addition> {
    let mut additions: Vec<Addition> = Vec::new();
    // Each part adds its own here: additions.extend(<part>::additions());
    additions.extend(windows());
    additions.extend(integration());
    additions.extend(crate::cuda::additions());
    additions
}

/// The apps' windows on the host.
fn windows() -> [Addition; 2] {
    [
        Addition::Unit {
            scope: Scope::User,
            name: windows::UNIT.to_owned(),
            text: windows::unit(),
            started: true,
        },
        Addition::File {
            path: windows::ENVIRONMENT.to_owned(),
            bytes: windows::environment().into_bytes(),
            mode: 0o644,
        },
    ]
}

/// The host's start menu, sound and files.
fn integration() -> impl Iterator<Item = Addition> {
    let units = dsl_integration::units::system().into_iter();
    let units = units.map(|(name, text, started)| Addition::Unit {
        scope: Scope::System,
        name: name.to_owned(),
        text,
        started,
    });
    let files = dsl_integration::units::files().into_iter();
    units.chain(files.map(|(path, text)| Addition::File {
        path,
        bytes: text.into_bytes(),
        mode: 0o644,
    }))
}
