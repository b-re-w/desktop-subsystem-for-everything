//! Windows: a process of the user's session without a window. A service of Windows' own is the
//! whole computer's and is set up by an administrator, and DSL is one user's.

use dsx_base::background_process::{spawn, Background};

use super::Launch;

pub fn launch(launch: &Launch<'_>) -> Result<(), String> {
    let mut background = Background::new(launch.program);
    background.args = launch.arguments.to_vec();
    spawn(&background).map(drop).map_err(|why| why.to_string())
}

/// Windows keeps nothing of a process that ended.
pub fn over() {}
