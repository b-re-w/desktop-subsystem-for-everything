//! `libcudart.so.12` of DSL's guest: the CUDA runtime, which PyTorch and what the compiler makes of
//! a program stand on.
//!
//! The runtime of the host does it, NVIDIA's own of the same version, beside the host's driver. A
//! program's kernels are registered there, under the addresses the program knows them by. What the
//! runtime and the driver have in common (streams, events, memory, copies, graphs, and a kernel
//! once it is known) goes to the driver as the program's own calls of the driver API do
//! (`libcuda.so.1`), so that memory of the program is used where it is.
//!
//! Loading this library asks nobody for anything. The host hears of a program with its first call.
//!
//! - [`parts`]: the program's kernels and variables;
//! - [`launch`]: running them;
//! - [`library`]: which version it is;
//! - [`api`]: the rest.

// What a program has in `libcuda.so.1`, a test has in itself.
#[cfg(test)]
use cuda as _;

mod api;
mod driver;
mod launch;
mod library;
mod parts;

use dsl_cuda_calls::wire::{Malformed, Reader, Writer};
use std::cell::Cell;
use std::ffi::CString;
use std::sync::atomic::AtomicBool;

/// This thread's part in the lines of `libcuda.so.1`, as the generated code uses them.
struct Lines;
static LINES: Lines = Lines;

/// The program registered kernels the host does not know yet.
static WAITING: AtomicBool = AtomicBool::new(false);

impl Lines {
    fn call(
        &self,
        number: u32,
        waits: bool,
        forget: u32,
        put: &mut dyn FnMut(&mut Writer),
        take: &mut dyn FnMut(&mut Reader<'_>) -> Result<(), Malformed>,
    ) -> i32 {
        if number != wire::LIBRARY {
            if let Err(error) = library::open() {
                return error;
            }
        }
        /// The host is not this library's other half.
        const UNKNOWN: i32 = 999;
        let mut to_host = Writer::default();
        put(&mut to_host);
        let (mut at, mut len) = (std::ptr::null(), 0);
        // SAFETY: the bytes, and two places to write.
        let result = unsafe {
            let bytes = &to_host.bytes;
            driver::dsl_cuda_call(
                number,
                waits,
                forget,
                bytes.as_ptr(),
                bytes.len(),
                &mut at,
                &mut len,
            )
        };
        if len == 0 {
            // A call that did not come through, or gives nothing back.
            return result;
        }
        // SAFETY: what the call gave back stays until this thread's next one.
        let answer = unsafe { std::slice::from_raw_parts(at, len) };
        match take(&mut Reader::new(answer)) {
            Ok(()) => result,
            Err(Malformed) => UNKNOWN,
        }
    }

    fn unsupported(&self, name: &str) -> i32 {
        let name = CString::new(name).unwrap_or_default();
        // SAFETY: a text.
        unsafe { driver::dsl_cuda_unsupported(name.as_ptr()) }
    }
}

/// An exported function by its name, for who looks for one.
#[derive(Clone, Copy)]
pub struct Export(pub *const ());

// SAFETY: the address of a function.
unsafe impl Send for Export {}
unsafe impl Sync for Export {}

/// An argument of some bytes that goes by value.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes<const N: usize>(pub [u8; N]);

/// The number at `at`, and 0 for null. The generated code asks for it where a call says so.
///
/// # Safety
///
/// `at` is null or can be read.
#[allow(dead_code)]
unsafe fn told<T: Copy + Default>(at: *const T) -> T {
    if at.is_null() {
        T::default()
    } else {
        // SAFETY: the caller's contract.
        unsafe { at.read_unaligned() }
    }
}

/// Gives `value` back through a pointer that may be null.
///
/// # Safety
///
/// `to` is null or can be written.
unsafe fn give<T>(to: u64, value: T) {
    if to != 0 {
        // SAFETY: the caller's contract.
        unsafe { (to as *mut T).write_unaligned(value) };
    }
}

/// The exported functions, and in `wire` what goes to the host for each.
#[allow(
    non_snake_case,
    clippy::all,
    clippy::missing_safety_doc,
    unused_variables
)]
pub mod calls {
    use super::*;
    include!(concat!(env!("OUT_DIR"), "/calls.rs"));
}

use calls::wire;

/// What the exported functions are made of, by their names.
#[allow(non_snake_case)]
mod own {
    pub use crate::api::exports::*;
}

/// `cudaError_t`, as far as this library says one by itself. The numbers are the driver's.
mod error {
    pub const INVALID_VALUE: i32 = 1;
    pub const INVALID_IMAGE: i32 = 200;
    pub const MISSING_CONFIGURATION: i32 = 52;
    pub const NOT_READY: i32 = 600;
}

thread_local! {
    /// The error of an earlier call, for who asks for it later.
    static LAST: Cell<i32> = const { Cell::new(0) };
    /// The runtime has a device on this thread.
    static BEGUN: Cell<bool> = const { Cell::new(false) };
    /// The context of a device that this thread began to use.
    static DEVICE: Cell<Option<(u64, i32)>> = const { Cell::new(None) };
}

/// Keeps an error for `cudaGetLastError`. That a stream is still at work is none.
fn noted(result: i32) -> i32 {
    if result != 0 && result != error::NOT_READY {
        let _ = LAST.try_with(|last| last.set(result));
    }
    result
}

fn context() -> u64 {
    let mut context = 0;
    // SAFETY: a word to write.
    let result = unsafe { driver::cuCtxGetCurrent(&mut context) };
    if result == 0 {
        context
    } else {
        0
    }
}

/// Has the runtime use `device` on this thread, or for -1 the one it would.
fn use_device(device: i32) -> Result<(), i32> {
    // SAFETY: a number.
    match unsafe { wire::begin(device) } {
        0 => {}
        error => return Err(error),
    }
    let _ = BEGUN.try_with(|begun| begun.set(true));
    let mut used = device;
    if device < 0 {
        // SAFETY: a word to write.
        let result = unsafe { wire::cudaGetDevice((&raw mut used).cast()) };
        if result != 0 {
            return Err(result);
        }
    }
    let _ = DEVICE.try_with(|kept| kept.set(Some((context(), used))));
    Ok(())
}

/// What is before a call that works on a device: the host knows this program's kernels, and the
/// runtime has a device on this thread.
fn begin() -> Result<(), i32> {
    parts::tell()?;
    if BEGUN.try_with(Cell::get) == Ok(true) {
        return Ok(());
    }
    use_device(-1)
}

/// The device this thread uses.
fn device() -> Result<i32, i32> {
    if let Ok(Some((of, device))) = DEVICE.try_with(Cell::get) {
        // The driver API may have changed the context.
        if of != 0 && of == context() {
            return Ok(device);
        }
    }
    let mut device = 0;
    // SAFETY: a word to write.
    match unsafe { wire::cudaGetDevice((&raw mut device).cast()) } {
        0 => Ok(device),
        error => Err(error),
    }
}
