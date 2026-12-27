//! Linux's time zone: `/etc/localtime` leads to it, and its folder tells when another link takes that one's place
//! (inotify). The service that `timedatectl` asks sets it so, and it is there on hosts without that service.

use std::io::Result;
use std::path::{Path, PathBuf};

use crate::file_watch::FileWatch;

const LINK: &str = "/etc/localtime";
/// What Debian's systems had beside it, for a host whose time zone is a file and no link.
const NAME: &str = "/etc/timezone";

pub(super) fn now() -> Option<String> {
    super::of_link(Path::new(LINK)).or_else(|| {
        let name = std::fs::read_to_string(NAME).ok()?;
        Some(name.trim().to_owned())
    })
}

pub(super) struct Watch(#[allow(dead_code)] FileWatch);

impl Watch {
    pub(super) fn new(changed: Box<dyn Fn() + Send + Sync>) -> Result<Self> {
        let files = || [LINK, NAME].map(PathBuf::from).into();
        FileWatch::new("time zone", files, changed).map(Self)
    }
}
