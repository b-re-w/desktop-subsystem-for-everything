//! A device that only an administrator may open, for the service, which has no more rights than the user.
//!
//! The service listens at a place that is made for one device alone, and the `dsl` command that the user typed
//! has the host ask for the rights ([`bring`]). Who has them then opens the device, if it is one that a guest
//! may have, and gives the open one there. They are not kept: no program that has them is left, and the
//! kernel's process never has them.

use std::path::Path;

use dsx_files::host_disk::Held;
use dsx_process::link_listener::LinkListener;
use dsx_transport::Listener;

use crate::channels;

#[cfg(windows)]
#[path = "rights.mingw.rs"]
mod host;
#[cfg(not(windows))]
#[path = "rights.native.rs"]
mod host;

/// Has the device `disk` opened with an administrator's rights, which the host asks the user for, and given to
/// the service at `place` after `key`.
pub fn bring(disk: &str, place: &str, key: &[u8]) -> Result<(), String> {
    host::bring(disk, place, key)
}

/// Opens the devices `disks` to be read, each or with why not, with an administrator's rights, which the host asks
/// the user for. They are the service's own then, and nobody can write them through these. An error when the user
/// allowed none.
pub fn read(state: &Path, disks: &[String]) -> Result<Vec<Result<Held, String>>, String> {
    host::read(state, disks)
}

/// What the `dsl` command does that [`bring`] or [`read`] started with those rights, with the words after
/// [`LEND`]. Another host needs no such program.
pub fn lend(words: &[&str]) -> Result<(), String> {
    host::lend(words)
}

/// The word that [`bring`] and [`read`] start the `dsl` command with on Windows.
pub const LEND: &str = "lend-disk";

/// Listens for one device, has `ask` bring it, which gets the place and the key, and gives it.
pub fn wait_for(
    state: &Path,
    ask: impl FnOnce(&str, &[u8]) -> Result<(), String>,
) -> Result<Held, String> {
    let came = wait_for_all(state, 1, ask)?.into_iter().next();
    came.unwrap_or_else(|| Err("nobody brought the disk".to_owned()))
}

/// As [`wait_for`], for `count` devices that come one after another, each or with why it was not opened.
fn wait_for_all(
    state: &Path,
    count: usize,
    ask: impl FnOnce(&str, &[u8]) -> Result<(), String>,
) -> Result<Vec<Result<Held, String>>, String> {
    let mut key = [0; 16];
    getrandom::getrandom(&mut key).map_err(|why| why.to_string())?;
    let name = format!("disk-{}", hex(&key[..8]));
    let place = channels::place(state, &name);
    let mut listener =
        LinkListener::bind_for_administrators(&place).map_err(|why| format!("{place}: {why}"))?;
    let closer = listener.closer();
    std::thread::scope(|scope| {
        let taking = scope.spawn(move || {
            let mut from = listener.accept_given().map_err(|why| why.to_string())?;
            let one = |_| {
                let (said, held) = Held::take(&mut from).map_err(|why| why.to_string())?;
                let is_asked = said == key;
                let other = || "another program gave a disk that nobody asked for".to_owned();
                is_asked.then_some(held).ok_or_else(other)
            };
            Ok((0..count).map(one).collect())
        });
        let asked = ask(&place, &key);
        // Whoever brings it is done by now, and nobody else comes.
        closer.close();
        let taken = taking
            .join()
            .unwrap_or_else(|_| Err("its thread ended".to_owned()));
        asked?;
        taken
    })
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr16_a_device_that_nobody_allowed_does_not_come() {
        let state = std::env::temp_dir().join(format!("dsl-rights-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        channels::make_folders(&state).unwrap();
        let refused = wait_for(&state, |_, _| {
            Err("an administrator did not allow it".into())
        });
        assert_eq!(refused.unwrap_err(), "an administrator did not allow it");
        // One that says it did, and gave none.
        assert!(wait_for(&state, |_, _| Ok(())).is_err());
        std::fs::remove_dir_all(state).unwrap();
    }
}
