//! Turning on what keeps DSL from using the computer's hypervisor, once the user of the setup
//! agreed, or the command line of an unattended one did: only what is off, with Windows' own
//! programs. Neither change takes effect before Windows starts again, and nothing here starts it.

use std::os::windows::process::CommandExt;
use std::process::Command;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS_REBOOT_REQUIRED, MAX_PATH};
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::registry::Key;

/// The optional feature that lets a program use the hypervisor.
const FEATURE: &str = "HypervisorPlatform";
/// The names of the two causes, as the setup screens pass them.
pub const FEATURE_OFF: &str = "hypervisor_platform_feature_off";
pub const LAUNCH_OFF: &str = "hypervisor_launch_off";
/// What asks for both.
const ALL: [&str; 2] = ["1", "all"];

/// Whether `asked`, words with commas between them, asks for `cause`.
pub fn asks_for(asked: &str, cause: &str) -> bool {
    asked
        .split([',', ' '])
        .any(|word| word == cause || ALL.contains(&word))
}

/// Turns on what is asked for and off. Says whether Windows has to start again for it.
pub fn turn_on(asked: &str, log: &mut dyn FnMut(&str)) -> Result<bool, String> {
    let mut restart = false;
    if asks_for(asked, FEATURE_OFF) {
        // It leaves a feature that is on as it is, and then needs no restart.
        let feature = format!("/FeatureName:{FEATURE}");
        let arguments = ["/Online", "/Enable-Feature", &feature, "/All"];
        let (code, said) = run("Dism.exe", &[&arguments[..], &["/NoRestart"]].concat())?;
        match code {
            0 => log(&format!("{FEATURE} is on")),
            code if code == ERROR_SUCCESS_REBOOT_REQUIRED as i32 => {
                log(&format!("{FEATURE} is on once Windows starts again"));
                restart = true;
            }
            code => return Err(format!("Dism.exe ended with {code}: {said}")),
        }
    }
    if asks_for(asked, LAUNCH_OFF) {
        let kept_off = started_without_hypervisor();
        let (_, entry) = run("bcdedit.exe", &["/enum", "{current}"])?;
        if kept_off || is_launch_off(&entry) {
            let set = ["/set", "{current}", "hypervisorlaunchtype", "auto"];
            let (code, said) = run("bcdedit.exe", &set)?;
            if code != 0 {
                return Err(format!("bcdedit.exe ended with {code}: {said}"));
            }
            log("the hypervisor starts with Windows from its next start on");
            restart = true;
        }
    }
    Ok(restart)
}

/// Whether the boot entry that `bcdedit` shows keeps the hypervisor from starting. The names and
/// values of a setting are the same in every language.
pub fn is_launch_off(entry: &str) -> bool {
    entry.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some("hypervisorlaunchtype")
            && words
                .next()
                .is_some_and(|value| value.eq_ignore_ascii_case("off"))
    })
}

/// Whether Windows was started with the hypervisor off.
fn started_without_hypervisor() -> bool {
    let options = Key::open_to_read(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control")
        .ok()
        .flatten()
        .and_then(|control| control.text("SystemStartOptions"))
        .unwrap_or_default();
    options
        .split_whitespace()
        .any(|option| option.eq_ignore_ascii_case("HYPERVISORLAUNCHTYPE=OFF"))
}

/// Runs a program of Windows' own system folder, and gives its exit code and what it said.
fn run(program: &str, arguments: &[&str]) -> Result<(i32, String), String> {
    let mut folder = [0u16; MAX_PATH as usize];
    // SAFETY: room of the length given.
    let length = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), folder.len() as u32) };
    let path = format!(
        r"{}\{program}",
        String::from_utf16_lossy(&folder[..length as usize])
    );
    let output = Command::new(&path)
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|why| format!("{path}: {why}"))?;
    let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok((output.status.code().unwrap_or(-1), said))
}
