//! Windows: a process of the user's session without a window. A service of Windows' own is the
//! whole computer's and is set up by an administrator, and DSL is one user's.
//!
//! It has the user's ordinary rights, also when an administrator's terminal needed DSL first: it
//! acts for the guest, whose programs were given none of an administrator's. They would have them
//! otherwise, in every shared folder and until DSL ends.

use dsx_base::background_process::{spawn, Background};
use dsx_base::user::ordinary_token;

use super::Launch;

pub fn launch(launch: &Launch<'_>) -> Result<(), String> {
    let mut background = Background::new(launch.program);
    background.args = launch.arguments.to_vec();
    background.token = ordinary_token().map_err(|why| why.to_string())?;
    spawn(&background).map(drop).map_err(|why| why.to_string())
}

/// Windows keeps nothing of a process that ended.
pub fn over() {}
