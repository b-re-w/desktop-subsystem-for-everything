//! The host's drives for a kernel in a container: the process beside the container opens their
//! files with the user's rights ([`Drives`]), and the kernel's process asks it ([`ask`]).

use crate::beside::{self, Beside, Serve};
use crate::contain::Container;
use dsx_files::folder::beside as files;
use std::io::Result;
use std::sync::Arc;

/// What the pipe is called.
const SERVICE: &str = "drives";

/// What the host's file calls need.
const STACK: usize = 256 << 10;

/// Opens the drives' files for the programs of a container, for as long as it is kept.
pub struct Drives {
    _beside: Beside,
}

impl Drives {
    /// Begins for the programs of `container`, with the rights of whom they run as.
    pub fn start(container: &Container) -> Result<Self> {
        let serve: Serve = Arc::new(|pipe| {
            let served = pipe.client().and_then(|client| files::serve(pipe, client));
            if let Err(why) = served {
                eprintln!("the host's drives are not opened for the kernel any more: {why}");
            }
        });
        Ok(Self {
            _beside: Beside::start(container, SERVICE, STACK, serve)?,
        })
    }
}

/// Has the drives' files opened by the process beside this one's container, when it is in one.
pub fn ask() {
    if let Some(container) = beside::container() {
        files::ask_through(move || beside::open(SERVICE, &container));
    }
}
