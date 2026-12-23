//! NVIDIA's management library of the host's driver, for one program of the guest.

use crate::handles::Handles;
use crate::serve::Library;
use crate::{word_at, Bytes, Program};
use dsl_cuda_calls::wire::{Malformed, Pointed, Reader, Writer};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// What the definition of the calls makes.
#[allow(
    non_snake_case,
    non_camel_case_types,
    unused_variables,
    unused_mut,
    clippy::all
)]
mod calls {
    use super::*;
    include!(concat!(env!("OUT_DIR"), "/nvml.rs"));
}

pub use calls::{Api, Kind, HASH};

/// What all threads of a program share.
pub struct Process {
    api: Api,
    program: Arc<dyn Program>,
    handles: Handles<Kind>,
    said: Mutex<BTreeSet<String>>,
}

impl Process {
    /// # Safety
    ///
    /// The functions are what their names say.
    pub unsafe fn new(api: Api, program: Arc<dyn Program>) -> Arc<Self> {
        Arc::new(Self {
            api,
            program,
            handles: Handles::default(),
            said: Mutex::new(BTreeSet::new()),
        })
    }
}

/// What a thread's calls are done with.
pub struct State {
    process: Arc<Process>,
    api: Functions,
}

/// The process, seen as its functions.
struct Functions(Arc<Process>);

impl std::ops::Deref for Functions {
    type Target = Api;

    fn deref(&self) -> &Api {
        &self.0.api
    }
}

impl State {
    pub fn new(process: &Arc<Process>) -> Self {
        Self {
            process: Arc::clone(process),
            api: Functions(Arc::clone(process)),
        }
    }

    fn unsupported(&self, name: &str) -> i32 {
        let mut said = self.process.said.lock().unwrap_or_else(|e| e.into_inner());
        if said.insert(name.to_owned()) {
            let line = format!("the host's NVML has no {name}, which a program asked for");
            self.process.program.say(&line);
        }
        calls::UNSUPPORTED
    }

    fn has(&self, kind: Kind, handle: u64) -> bool {
        handle == 0 || self.process.handles.has(kind, handle)
    }

    /// Devices stay as long as the library does. A part of a device goes with it.
    fn made(&self, kind: Kind, handle: u64, asked_of: &[(Kind, u64)]) {
        let part = kind == Kind::nvmlComputeInstance_t;
        let parent = asked_of
            .iter()
            .copied()
            .find(|&(parent, _)| part && parent == Kind::nvmlGpuInstance_t);
        self.process.handles.add(kind, handle, parent);
    }

    fn dropped(&self, kind: Kind, handle: u64) {
        self.process.handles.remove(kind, handle);
    }

    fn gave(&self, _what: &str, _bytes: &[u8]) {}

    fn device(&self, _address: u64) -> bool {
        false
    }

    fn lent(&self, _address: u64, _len: u64) -> bool {
        false
    }
}

impl Library for State {
    fn run(&mut self, call: u32, from: &mut Reader<'_>, to: &mut Writer) -> Result<i32, Malformed> {
        // SAFETY: the library's functions are what their names say, as who loaded it said.
        unsafe { calls::run(self, call, from, to) }
    }
}

/// The calls that are the host's side's own.
#[allow(clippy::missing_safety_doc)]
mod own {
    use super::*;

    pub unsafe fn offered(state: &mut State, bits: &mut Pointed, _size: usize) -> i32 {
        if let Some(bits) = bits.bytes_mut() {
            for number in dsl_cuda_calls::generate::FIRST as usize..bits.len() * 8 {
                if state.api.has(calls::name(number as u32)) {
                    bits[number / 8] |= 1 << (number % 8);
                }
            }
        }
        0
    }

    pub unsafe fn text(
        state: &mut State,
        of: i32,
        text: &mut Pointed,
        _room: usize,
        size: &mut Pointed,
    ) -> i32 {
        let Some(ask) = state.api.nvmlErrorString else {
            return state.unsupported("nvmlErrorString");
        };
        // SAFETY: the library gives a text for any number, and keeps it.
        let found = unsafe { std::ffi::CStr::from_ptr(ask(of).cast()) }.to_bytes();
        if let Some(to) = text.bytes_mut() {
            let len = to.len().min(found.len());
            to[..len].copy_from_slice(&found[..len]);
        }
        if let Some(size) = size.bytes_mut() {
            size.copy_from_slice(&(found.len() as u64).to_le_bytes());
        }
        0
    }
}
