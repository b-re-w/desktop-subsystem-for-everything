//! The one place where DSL's parts join the guest.
//!
//! A part (`windows`, `integration`, `cuda`, `graphics`) adds the units and files it needs in every
//! distribution here, as [`Addition`]s. Its programs are in the guest's first files, under
//! `/dsl/<part>/`, which every distribution sees at `/run/dsl/parts/<part>/`: a unit names them
//! there. Nothing is written to a distribution's own disk.

use crate::units::{Addition, Scope, HOST_IDLE_JOBS};

#[path = "../../compositor/src/units.rs"]
mod windows;

/// What every part adds to every distribution, in the order the parts start.
pub fn additions() -> Vec<Addition> {
    let mut additions: Vec<Addition> = Vec::new();
    // Each part adds its own here: additions.extend(<part>::additions());
    additions.extend(windows());
    additions.extend(integration());
    additions.extend(crate::cuda::additions());
    additions.extend(crate::graphics::additions());
    if host_has_programs() {
        additions.extend(programs());
    }
    additions
}

/// What tells the host what the user installs and what a start runs, in a distribution whose system comes in
/// pieces.
pub fn in_pieces() -> impl Iterator<Item = Addition> {
    let files = dsl_integration::units::after_installing().into_iter();
    let files = files.map(|(path, text)| Addition::File {
        path: path.to_owned(),
        bytes: text.into_bytes(),
        mode: 0o644,
    });
    // Those run while the host is idle, and nothing starts them before.
    let jobs = HOST_IDLE_JOBS.iter();
    let jobs: Vec<String> = jobs.map(|job| format!("{}.timer", job.name)).collect();
    let units = dsl_integration::units::in_pieces(&jobs).into_iter();
    files.chain(units.map(|(name, text, started)| Addition::Unit {
        scope: Scope::System,
        name: name.to_owned(),
        text,
        started,
    }))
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

/// Whether the host has programs of Windows, which the distributions then run.
pub fn host_has_programs() -> bool {
    std::path::Path::new("/dev")
        .join(format!("host-{}", dsl_run_protocol::LINK))
        .exists()
}

/// The programs of a Windows host.
fn programs() -> [Addition; 2] {
    [
        // systemd tells the kernel of the formats a distribution has files for, and clears the
        // whole list first, as it does when it stops. The list is every distribution's.
        Addition::File {
            path: "/usr/lib/systemd/system/systemd-binfmt.service.d/50-dsl.conf".to_owned(),
            bytes: format!(
                "[Service]\nExecStop=\nExecStartPost=-{} {}\n",
                dsl_run::PROGRAM,
                dsl_run::REGISTER
            )
            .into_bytes(),
            mode: 0o644,
        },
        // A shell that DSL did not open, or whose files set the PATH anew, has the host's too.
        Addition::File {
            path: "/etc/profile.d/dsl-windows-path.sh".to_owned(),
            bytes: format!(
                "if [ -r {0} ] && read -r dsl_path < {0} && [ -n \"$dsl_path\" ]; then\n\
                 \x20   case \":$PATH:\" in\n\
                 \x20       *\":$dsl_path:\"*) ;;\n\
                 \x20       *) PATH=\"$PATH:$dsl_path\" ;;\n\
                 \x20   esac\n\
                 fi\n\
                 unset dsl_path\n",
                dsl_run_protocol::PATHS
            )
            .into_bytes(),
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
