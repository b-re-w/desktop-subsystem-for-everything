//! What a Windows host does for `dsw-host-core`, and the guest that the apps run in.

use std::path::{Path, PathBuf};

use dsw_host_core::app::{App, Id, Program};
use dsw_host_core::sandbox::{Ended, Guest, Host, Run, Sandbox};
use dsx_base::user_folders::{own_folder, UserFolder};

use crate::entries::{name_of, Entries};
use crate::records::{system_folders, Records};

pub struct Windows {
    /// Where the apps are written down.
    pub records: Records,
    /// What the names begin with that the host tells the apps from others by.
    pub name: String,
    /// The folder of DSW's programs.
    pub programs: PathBuf,
    /// The folder of the user's start menu.
    pub menu: PathBuf,
}

/// The apps of this user, with the programs beside this one.
pub fn of_this_user() -> Result<Sandbox<Windows, NoGuest>, String> {
    let own = std::env::current_exe().map_err(|why| format!("finding this program: {why}"))?;
    let programs = own.parent().unwrap_or(Path::new("")).to_owned();
    Ok(Sandbox {
        host: Windows {
            records: Records(
                own_folder(UserFolder::LocalAppData)?
                    .join("DSW")
                    .join("apps"),
            ),
            name: "DSW".to_owned(),
            programs,
            menu: own_folder(UserFolder::RoamingAppData)?
                .join(r"Microsoft\Windows\Start Menu\Programs"),
        },
        guest: NoGuest,
    })
}

impl Windows {
    fn entries(&self, id: &Id) -> Entries<'_> {
        Entries {
            menu: &self.menu,
            programs: &self.programs,
            app: name_of(&self.name, id),
            records: &self.records,
        }
    }
}

impl Host for Windows {
    fn records(&self) -> Result<Vec<String>, String> {
        self.records.all()
    }

    fn record(&self, id: &Id) -> Result<Option<String>, String> {
        self.records.read(id)
    }

    fn claim(&self, id: &Id, record: &str) -> Result<bool, String> {
        self.records.claim(id, record)
    }

    fn keep(&self, id: &Id, record: &str) -> Result<(), String> {
        self.records.keep(id, record)
    }

    fn system_folders(&self) -> Result<Vec<String>, String> {
        system_folders()
    }

    fn show_app(&self, app: &App, pictures: &[Option<Vec<u8>>]) -> Result<(), String> {
        self.records.keep_pictures(&app.id, pictures)?;
        self.entries(&app.id).show(app)
    }

    fn remove(&self, id: &Id) -> Result<(), String> {
        self.entries(id).remove(&self.records.folder(id))?;
        self.records.forget(id)
    }
}

/// In place of the guest while its kernel does not start an app yet. An app needs the kernel to run the
/// guest's system, and DSW's own program in it that is asked here (what installs, runs and removes there).
/// Neither is there, so nothing is said to be done that is not.
pub struct NoGuest;

/// Why, in words for the user.
pub const NOT_YET: &str =
    "this version of DSW does not run apps yet: its own kernel, on which they are \
                           to run, does not start the guest's system so far";

impl Guest for NoGuest {
    fn ready(&self) -> Result<(), String> {
        Err(NOT_YET.to_owned())
    }

    fn bring(&self, _: &Id, _: &Path) -> Result<Program, String> {
        Err(NOT_YET.to_owned())
    }

    fn run(&self, _: Run, _: &mut dyn FnMut(&Ended) -> bool) -> Result<Ended, String> {
        Err(NOT_YET.to_owned())
    }

    fn programs(&self, _: &Id) -> Result<Vec<Program>, String> {
        Err(NOT_YET.to_owned())
    }

    fn picture(&self, _: &Program) -> Result<Option<Vec<u8>>, String> {
        Err(NOT_YET.to_owned())
    }

    /// There is nothing of an app in a guest that never ran one, so what the host has can go.
    fn remove(&self, _: &Id) -> Result<(), String> {
        Ok(())
    }
}
