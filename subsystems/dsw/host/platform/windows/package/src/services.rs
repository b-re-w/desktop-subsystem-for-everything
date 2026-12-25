//! Services. The host runs them outside of every container, so none can be installed. This asks for
//! each all the same, as any installer does: the host refuses, and the library in this program tells
//! the sandbox, which tells the user when the app cannot do without.

use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Services::{
    CloseServiceHandle, CreateServiceW, OpenSCManagerW, SC_MANAGER_CREATE_SERVICE,
    SERVICE_ALL_ACCESS,
};

use crate::install::Installation;
use crate::msi::{wide, Result};

/// The package says that the installation fails without the service.
const IS_NEEDED: i32 = 0x8000;

impl Installation {
    pub fn install_services(&self) -> Result<()> {
        let columns = "Name DisplayName ServiceType StartType ErrorControl Component_";
        for row in self.database.table("ServiceInstall", columns)? {
            let Some(component) = self.component(&row.text(6)) else {
                continue;
            };
            let name = self.session.format(&row.text(1))?;
            let program = self.key_path(component)?.unwrap_or_default();
            let error = row.number(5).unwrap_or(0);
            let letters = [
                &name,
                &self.session.format(&row.text(2))?,
                &format!("\"{program}\""),
            ]
            .map(|text| wide(text));
            // SAFETY: every text ends with a zero, and what is opened is closed.
            let refused = unsafe {
                let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CREATE_SERVICE);
                let service = if manager.is_null() {
                    null_mut()
                } else {
                    CreateServiceW(
                        manager,
                        letters[0].as_ptr(),
                        letters[1].as_ptr(),
                        SERVICE_ALL_ACCESS,
                        row.number(3).unwrap_or(0) as u32,
                        row.number(4).unwrap_or(0) as u32,
                        (error & !IS_NEEDED) as u32,
                        letters[2].as_ptr(),
                        null(),
                        null_mut(),
                        null(),
                        null(),
                        null(),
                    )
                };
                let why = service.is_null().then(std::io::Error::last_os_error);
                for handle in [service, manager] {
                    if !handle.is_null() {
                        CloseServiceHandle(handle);
                    }
                }
                why
            };
            if let Some(why) = refused {
                let said = format!("installing the service {name}: {why}");
                if error & IS_NEEDED != 0 {
                    return Err(said);
                }
                eprintln!("{said}");
            }
        }
        Ok(())
    }
}
