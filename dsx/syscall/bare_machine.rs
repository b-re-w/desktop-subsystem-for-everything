//! The compartment itself, on a host that can make one ([`crate::bare`]).

use super::{Controller, Counts, Fault, Left, Standing, Start, LOCAL_APIC};
use dsx_memory::Pool;
use std::io::{Error, Result};

#[cfg(target_os = "linux")]
#[path = "bare.linuxX64.rs"]
mod host;
#[cfg(windows)]
#[path = "bare.mingwX64.rs"]
mod host;

/// Stops a compartment's run from another thread ([`Bare::stopper`]). It may outlive the compartment.
#[derive(Clone)]
pub struct Stopper(host::Stopper);

impl Stopper {
    /// Has the run end with [`Left::Interrupted`], or the next one when none is going on. The one after it
    /// goes on where the code stood.
    pub fn stop(&self) -> Result<()> {
        self.0.stop()
    }
}

/// A compartment with one processor and the whole of a pool as its memory.
pub struct Bare<'a> {
    host: host::Bare<'a>,
}

impl<'a> Bare<'a> {
    /// One whose memory is `pool`, from address 0. `name` is the hypervisor's, as the code reads it.
    /// Nothing of the pool is taken for it: what is not there yet comes as the code reaches for it.
    pub fn new(pool: &'a Pool, name: &[u8; 12]) -> Result<Self> {
        Self::made(pool, name, false)
    }

    /// As [`Bare::new`], with the last faults of the code kept ([`Bare::faults`]), for whoever looks into it.
    /// Each leaves the compartment and goes back to the code, which costs time. An error of the kind
    /// [`std::io::ErrorKind::Unsupported`] where the host has no way for it.
    pub fn watching(pool: &'a Pool, name: &[u8; 12]) -> Result<Self> {
        Self::made(pool, name, true)
    }

    fn made(pool: &'a Pool, name: &[u8; 12], watch: bool) -> Result<Self> {
        if pool.len() > LOCAL_APIC {
            return Err(Error::other(
                "the guest's memory reaches the address of the processor's own interrupt controller",
            ));
        }
        Ok(Self {
            host: host::Bare::new(pool, *name, watch)?,
        })
    }

    /// The last faults, the oldest first. None where they are not kept.
    pub fn faults(&self) -> Vec<Fault> {
        self.host.faults()
    }

    /// What stops its run from another thread. An error of the kind [`std::io::ErrorKind::Unsupported`] on a
    /// host that has no way for it here.
    pub fn stopper(&self) -> Result<Stopper> {
        self.host.stopper().map(Stopper)
    }

    pub fn counts(&self) -> Counts {
        self.host.counts()
    }

    /// The processor's own interrupt controller. `None` on a host that does not tell.
    pub fn controller(&self) -> Option<Controller> {
        self.host.controller()
    }

    pub fn start(&mut self, start: &Start) -> Result<()> {
        self.host.start(start)
    }

    /// Runs the code until it leaves. A read that was not answered reads zeros.
    pub fn run(&mut self) -> Result<Left> {
        self.host.run()
    }

    /// Answers the read that the last run ended with.
    pub fn give(&mut self, value: u64) -> Result<()> {
        self.host.give(value)
    }

    /// Has the instruction that the last run ended with fail, as one does for a register that a
    /// processor has not.
    pub fn refuse(&mut self) -> Result<()> {
        self.host.refuse()
    }

    pub fn standing(&self) -> Result<Standing> {
        self.host.standing()
    }
}
