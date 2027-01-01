//! Windows: a process of the user's session without a window. A service of Windows' own is the
//! whole computer's and is set up by an administrator, and DSL is one user's.
//!
//! It has the user's ordinary rights, also when an administrator's terminal needed DSL first: it
//! acts for the guest, whose programs were given none of an administrator's. They would have them
//! otherwise, in every shared folder and until DSL ends.
//!
//! It is a child of the desktop, as what the user starts there is, and not of the terminal that needed DSL
//! first: the task manager would show DSL as a part of that terminal, and ending the terminal with what is
//! below it would end every distribution.

use dsx_base::background_process::{spawn, Background};
use dsx_base::user::ordinary_token;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use super::Launch;

pub fn launch(launch: &Launch<'_>) -> Result<(), String> {
    let mut background = Background::new(launch.program);
    background.args = launch.arguments.to_vec();
    background.token = ordinary_token().map_err(|why| why.to_string())?;
    background.under = desktop();
    // A desktop that was ended, or is another user's, is no reason to start nothing.
    (spawn(&background))
        .or_else(|why| match background.under.take() {
            Some(_) => spawn(&background),
            None => Err(why),
        })
        .map(drop)
        .map_err(|why| why.to_string())
}

/// The process of the user's desktop, where there is one.
fn desktop() -> Option<u32> {
    let mut process = 0;
    // SAFETY: plain calls, and a place for the number.
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut process) };
    (process != 0).then_some(process)
}

/// Windows keeps nothing of a process that ended.
pub fn over() {}
