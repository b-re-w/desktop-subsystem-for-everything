//! On Windows the `dsl` command starts itself once more through the consent prompt. That one opens the device
//! and gives it to the service that asked, which must be the one of the same installation: a program that
//! starts this one with another place gets nothing. For the disks that a distribution reads the service starts
//! the command itself, for all of them at once.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use dsx_base::user::current_user_sid;
use dsx_files::host_disk::{check, open_device, open_to_read, Held};
use dsx_process::link_listener::give_to;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NO_CONSOLE, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_HIDE};

use super::{hex, wait_for_all, LEND};

/// The word after [`LEND`] with which the disks are opened to be read alone.
const READS: &str = "read";

pub fn bring(disk: &str, place: &str, key: &[u8]) -> Result<(), String> {
    // Before anybody is asked for a disk that no guest is given.
    check(disk)?;
    let user = current_user_sid().map_err(|why| why.to_string())?;
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    run(&own, &[LEND, disk, place, &hex(key), &user], false).map_err(|why| format!("{disk}: {why}"))
}

pub fn read(state: &Path, disks: &[String]) -> Result<Vec<Result<Held, String>>, String> {
    let user = current_user_sid().map_err(|why| why.to_string())?;
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    let (own, all) = (own.with_file_name("dsl.exe"), disks.join(","));
    wait_for_all(state, disks.len(), |place, key| {
        run(&own, &[LEND, READS, &all, place, &hex(key), &user], true)
    })
}

/// Runs the `dsl` command at `own` through the consent prompt with `words`, none of which has a blank or a
/// quotation mark, and returns once it ended. `in_front` says that the user works with a window of another
/// program, before which the prompt is to come.
fn run(own: &Path, words: &[&str], in_front: bool) -> Result<(), String> {
    let words = words.join(" ");
    // SAFETY: it takes nothing, and gives no window when there is none.
    let window = if in_front {
        unsafe { GetForegroundWindow() }
    } else {
        std::ptr::null_mut()
    };
    let wide = |text: &std::ffi::OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let (verb, file) = (wide("runas".as_ref()), wide(own.as_os_str()));
    let words = wide(words.as_ref());
    let mut asked = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE,
        hwnd: window,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: words.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    // SAFETY: texts that end in zero and outlive the call, and a structure of the size that it says.
    if unsafe { ShellExecuteExW(&mut asked) } == 0 {
        let why = std::io::Error::last_os_error();
        return Err(match why.raw_os_error() {
            Some(code) if code == ERROR_CANCELLED as i32 => {
                "an administrator did not allow it".to_owned()
            }
            _ => why.to_string(),
        });
    }
    // What went wrong there the service hears and says.
    // SAFETY: the process that was just started, whose handle is this function's.
    unsafe {
        WaitForSingleObject(asked.hProcess, INFINITE);
        CloseHandle(asked.hProcess);
    }
    Ok(())
}

pub fn lend(words: &[&str]) -> Result<(), String> {
    let (disks, place, key, user, reads) = match words {
        [disk, place, key, user] => (vec![*disk], place, key, user, false),
        [READS, disks, place, key, user] => (disks.split(',').collect(), place, key, user, true),
        _ => return Err(format!("{LEND} is a part of `dsl mount`")),
    };
    let key: Option<Vec<u8>> = (0..key.len() / 2)
        .map(|at| u8::from_str_radix(key.get(at * 2..at * 2 + 2)?, 16).ok())
        .collect();
    let key = key.ok_or("a key that is none")?;
    let own = std::env::current_exe().and_then(|own| own.canonicalize());
    let service = own
        .map_err(|why| why.to_string())?
        .with_file_name("dsl-hostd.exe");
    let is_it = |program: &Path| {
        program
            .canonicalize()
            .is_ok_and(|program| program == service)
    };
    let mut to = give_to(place, user, is_it).map_err(|why| format!("{place}: {why}"))?;
    let mut failed = Ok(());
    for disk in disks {
        let opened = if reads {
            open_to_read(disk)
        } else {
            open_device(disk)
        };
        match opened {
            Ok(held) => held.give(&mut to, &key).map_err(|why| why.to_string())?,
            Err(why) => {
                let _ = dsx_files::host_disk::refuse(&mut to, &key, &why);
                failed = Err(why);
            }
        }
    }
    failed
}
