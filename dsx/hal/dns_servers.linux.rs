//! The DNS servers Linux's resolver asks: those `/etc/resolv.conf` names.
//!
//! Where systemd-resolved answers, that file names only the resolver itself (127.0.0.53), and the
//! servers it asks are in a file of its own. Both are written anew when a network changes, and
//! their folders tell of it (inotify).

use std::io::{ErrorKind, Result};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use crate::file_watch::FileWatch;

const RESOLV_CONF: &str = "/etc/resolv.conf";
/// The servers systemd-resolved asks.
const RESOLVED: &str = "/run/systemd/resolve/resolv.conf";
/// Where systemd-resolved listens for the host's programs.
const STUB: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 53));

fn read(path: &str) -> Result<Vec<IpAddr>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(super::of_resolv_conf(&text)),
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(why) => Err(why),
    }
}

pub(super) fn now() -> Result<Vec<IpAddr>> {
    let named = read(RESOLV_CONF)?;
    if !named.contains(&STUB) {
        return Ok(named);
    }
    let asked = read(RESOLVED)?;
    Ok(if asked.is_empty() { named } else { asked })
}

/// The files that name servers, where they are now: `/etc/resolv.conf` is often a link.
fn files() -> Vec<PathBuf> {
    let mut files = vec![PathBuf::from(RESOLV_CONF), PathBuf::from(RESOLVED)];
    files.extend(std::fs::canonicalize(RESOLV_CONF).ok());
    files.sort();
    files.dedup();
    files
}

/// Hears of each change on a thread that waits for nothing else.
pub(super) struct Watch(#[allow(dead_code)] FileWatch);

impl Watch {
    pub(super) fn new(changed: Box<dyn Fn() + Send + Sync>) -> Result<Self> {
        FileWatch::new("dns servers", files, changed).map(Self)
    }
}
