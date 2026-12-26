//! The container of an app, and the capabilities it has: one for each thing the user allowed.

use std::path::PathBuf;
use std::ptr::null_mut;

use dsw_host_core::app::Permissions;
use dsx_base::user::text_of_sid;
use windows_sys::Win32::Foundation::{LocalFree, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile,
    DeriveAppContainerSidFromAppContainerName, GetAppContainerFolderPath,
};
use windows_sys::Win32::Security::{
    DeriveCapabilitySidsFromName, FreeSid, PSID, SID_AND_ATTRIBUTES,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;

use crate::{failed, wide};

/// The attribute of a capability that is in force (`SE_GROUP_ENABLED`).
const ENABLED: u32 = 4;

/// The kinds of devices, by the numbers drivers know them by. The host asks for these in the
/// container's token when a device is opened.
const CAMERAS: u128 = 0xe5323777_f976_4f5b_9b55_b94699c46e44;
/// Devices on USB, and those of them that the host's own USB driver hands to programs.
const USB: [u128; 2] = [
    0xa5dcbf10_6530_11d2_901f_00c04fb951ed,
    0xdee824ef_729b_4a0e_9c14_b7117d33a817,
];

pub struct Container {
    name: String,
    sid: PSID,
}

fn result(doing: &str, code: i32) -> Result<(), String> {
    match code {
        0.. => Ok(()),
        _ => Err(format!(
            "{doing}: {}",
            std::io::Error::from_raw_os_error(code)
        )),
    }
}

impl Container {
    /// Makes the container `name` of this user. The host makes a folder for it that programs
    /// inside may use.
    pub fn make(name: &str) -> Result<Container, String> {
        let letters = wide(name);
        let mut sid = null_mut();
        // SAFETY: the name ends with a zero; no capability is kept with the container.
        let made = unsafe {
            CreateAppContainerProfile(
                letters.as_ptr(),
                letters.as_ptr(),
                letters.as_ptr(),
                std::ptr::null(),
                0,
                &mut sid,
            )
        };
        if made == (0x8007_0000 | ERROR_ALREADY_EXISTS) as i32 {
            return Container::of(name);
        }
        result("making the app's container", made)?;
        Ok(Container {
            name: name.to_owned(),
            sid,
        })
    }

    /// The container `name`, whether it was made or not.
    pub fn of(name: &str) -> Result<Container, String> {
        let letters = wide(name);
        let mut sid = null_mut();
        // SAFETY: the name ends with a zero.
        let known =
            unsafe { DeriveAppContainerSidFromAppContainerName(letters.as_ptr(), &mut sid) };
        result("naming the app's container", known)?;
        Ok(Container {
            name: name.to_owned(),
            sid,
        })
    }

    /// The container's identifier. It lives as long as this value.
    pub fn sid(&self) -> PSID {
        self.sid
    }

    pub fn sid_text(&self) -> Result<String, String> {
        // SAFETY: the container's own identifier.
        unsafe { text_of_sid(self.sid) }.map_err(|why| format!("naming the app's container: {why}"))
    }

    /// The folder the host made for the container.
    pub fn folder(&self) -> Result<PathBuf, String> {
        let sid = wide(&self.sid_text()?);
        let mut path = null_mut();
        // SAFETY: the identifier ends with a zero, and what is returned is freed below.
        unsafe {
            result(
                "finding the folder of the app's container",
                GetAppContainerFolderPath(sid.as_ptr(), &mut path),
            )?;
            let length = (0..).take_while(|at| *path.add(*at) != 0).count();
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(path, length));
            CoTaskMemFree(path.cast());
            Ok(PathBuf::from(text))
        }
    }

    /// Removes the container, with the folder and the settings the host keeps for it.
    pub fn remove(self) -> Result<(), String> {
        let name = wide(&self.name);
        // SAFETY: the name ends with a zero.
        result("removing the app's container", unsafe {
            DeleteAppContainerProfile(name.as_ptr())
        })
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: the identifier is this value's own, freed the way its maker says.
        unsafe { FreeSid(self.sid) };
    }
}

/// What an app may use, as the host's kernel knows it.
pub struct Capabilities(Vec<PSID>);

impl Capabilities {
    pub fn of(may: &Permissions) -> Result<Capabilities, String> {
        let mut all = Capabilities(Vec::new());
        if may.network {
            // Connections out, connections in, and either with the local network.
            for name in [
                "internetClient",
                "internetClientServer",
                "privateNetworkClientServer",
            ] {
                all.name(name)?;
            }
        }
        if may.microphone {
            all.name("microphone")?;
        }
        if may.camera {
            all.name("webcam")?;
            all.device(CAMERAS)?;
        }
        if may.usb {
            for kind in USB {
                all.device(kind)?;
            }
        }
        Ok(all)
    }

    fn name(&mut self, name: &str) -> Result<(), String> {
        let letters = wide(name);
        let (mut groups, mut group_count) = (null_mut::<PSID>(), 0);
        let (mut found, mut count) = (null_mut::<PSID>(), 0);
        // SAFETY: the name ends with a zero, and everything returned is freed or kept here.
        unsafe {
            if DeriveCapabilitySidsFromName(
                letters.as_ptr(),
                &mut groups,
                &mut group_count,
                &mut found,
                &mut count,
            ) == 0
            {
                return Err(failed(&format!("allowing {name}")));
            }
            for at in 0..group_count as usize {
                LocalFree(*groups.add(at));
            }
            LocalFree(groups.cast());
            for at in 0..count as usize {
                self.0.push(*found.add(at));
            }
            LocalFree(found.cast());
        }
        Ok(())
    }

    /// Devices of a kind. The capability is named by the four numbers the kind is kept in.
    fn device(&mut self, kind: u128) -> Result<(), String> {
        let mut sid = null_mut();
        let text = wide(&device_sid(kind));
        // SAFETY: the text ends with a zero.
        if unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut sid) } == 0 {
            return Err(failed("allowing a kind of device"));
        }
        self.0.push(sid);
        Ok(())
    }

    /// As the host is told them. They live as long as this value.
    pub fn list(&self) -> Vec<SID_AND_ATTRIBUTES> {
        self.0
            .iter()
            .map(|sid| SID_AND_ATTRIBUTES {
                Sid: *sid,
                Attributes: ENABLED,
            })
            .collect()
    }
}

impl Drop for Capabilities {
    fn drop(&mut self) {
        for sid in &self.0 {
            // SAFETY: each was allocated by the host for this value.
            unsafe { LocalFree(*sid) };
        }
    }
}

fn device_sid(kind: u128) -> String {
    let [a, b, c, d, e, f, g, h, rest @ ..] = kind.to_be_bytes();
    let [i, j, k, l, m, n, o, p] = rest;
    // The first three numbers of the kind are kept with their lowest byte first.
    let words = [[d, c, b, a], [f, e, h, g], [i, j, k, l], [m, n, o, p]].map(u32::from_le_bytes);
    let [a, b, c, d] = words;
    format!("S-1-15-3-{a}-{b}-{c}-{d}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_an_app_has_a_capability_only_for_what_the_user_allowed() {
        assert!(Capabilities::of(&Permissions::default())
            .unwrap()
            .list()
            .is_empty());
        let mut count = 0;
        for name in ["network", "camera", "microphone", "usb"] {
            let mut may = Permissions::default();
            may.set(name, true);
            let given = Capabilities::of(&may).unwrap().list().len();
            assert!(given > 0, "{name}");
            count += given;
        }
        let mut all = Permissions::default();
        for name in ["network", "camera", "microphone", "usb"] {
            all.set(name, true);
        }
        assert_eq!(Capabilities::of(&all).unwrap().list().len(), count);
    }

    #[test]
    fn w_fr11_a_kind_of_device_is_named_as_it_is_kept() {
        assert_eq!(
            device_sid(0x0000_0001_0002_0003_0405_0607_0809_0a0b),
            format!(
                "S-1-15-3-1-{}-{}-{}",
                0x0003_0002, 0x0706_0504, 0x0b0a_0908_u32
            )
        );
    }
}
