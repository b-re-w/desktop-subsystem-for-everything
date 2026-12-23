//! The thread's context, and what a program keeps with a context.
//!
//! The runtime asks for the thread's context and sets the same one again before nearly every
//! call, so the library remembers it. What changes it otherwise says so (`forget` in the
//! definition of the calls).

use crate::{done, error, give, list, wire, LINES};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

thread_local! {
    /// The context, and which state of things it is from.
    static CURRENT: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}

/// This thread's context, 0 for none.
pub fn current() -> Result<u64, i32> {
    let now = LINES.memory();
    if let Ok(Some((of, context))) = CURRENT.try_with(Cell::get) {
        if of == now {
            return Ok(context);
        }
    }
    let mut context = 0u64;
    // SAFETY: a word to write.
    match unsafe { wire::cuCtxGetCurrent((&raw mut context).cast()) } {
        0 => {
            let _ = CURRENT.try_with(|current| current.set(Some((now, context))));
            Ok(context)
        }
        error => Err(error),
    }
}

/// What a program has run on a value it kept when the context ends.
type Destroy = unsafe extern "C" fn(context: u64, key: u64, value: u64);

/// Values by context and key.
struct Kept {
    values: BTreeMap<(u64, u64), (u64, Option<Destroy>)>,
    /// The contexts that belong to devices.
    primary: BTreeMap<i32, u64>,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept {
    values: BTreeMap::new(),
    primary: BTreeMap::new(),
});

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|held| held.into_inner())
}

/// Null and -1 mean the thread's own context.
fn which(context: u64) -> Result<u64, i32> {
    match context {
        0 | u64::MAX => current(),
        context => Ok(context),
    }
}

/// The table of a context's own storage, which the runtime keeps its state of a context in.
pub mod storage {
    use super::*;

    pub unsafe extern "C" fn put(
        context: u64,
        key: u64,
        value: u64,
        destroy: Option<Destroy>,
    ) -> i32 {
        match which(context) {
            Ok(context) => {
                kept().values.insert((context, key), (value, destroy));
                0
            }
            Err(error) => error,
        }
    }

    pub unsafe extern "C" fn delete(context: u64, key: u64) -> i32 {
        match which(context) {
            Ok(context) => {
                kept().values.remove(&(context, key));
                0
            }
            Err(error) => error,
        }
    }

    pub unsafe extern "C" fn get(value: *mut u8, context: u64, key: u64) -> i32 {
        match which(context) {
            Ok(context) => match kept().values.get(&(context, key)) {
                Some(&(found, _)) => {
                    // SAFETY: the caller's pointer.
                    unsafe { give(value, found) };
                    0
                }
                None => error::INVALID_HANDLE,
            },
            Err(error) => error,
        }
    }
}

/// The context ended: what was kept with it goes.
fn gone(context: u64) {
    let values: Vec<_> = {
        let mut kept = kept();
        let keys = kept.values.range((context, 0)..=(context, u64::MAX));
        let keys: Vec<_> = keys.map(|(&key, _)| key).collect();
        let mut values = Vec::new();
        for key in keys {
            values.extend(kept.values.remove(&key).map(|value| (key.1, value)));
        }
        values
    };
    for (key, (value, destroy)) in values {
        if let Some(destroy) = destroy {
            // SAFETY: what the program said to call, once, now that the lock is free again.
            unsafe { destroy(context, key, value) };
        }
    }
}

/// The device's own context, which is the same one for as long as the process lives.
pub fn primary(device: i32) -> Option<u64> {
    kept().primary.get(&device).copied()
}

/// The device's own context may have ended.
fn primary_gone(device: i32) {
    let (mut flags, mut active) = (0u32, 0i32);
    // SAFETY: two words to write.
    let asked = unsafe {
        wire::cuDevicePrimaryCtxGetState(device, (&raw mut flags).cast(), (&raw mut active).cast())
    };
    if asked == 0 && active == 0 {
        let context = kept().primary.get(&device).copied();
        if let Some(context) = context {
            gone(context);
        }
    }
}

/// The exported functions.
#[allow(non_snake_case, clippy::missing_safety_doc, unsafe_op_in_unsafe_fn)]
pub mod exports {
    use super::*;

    pub unsafe fn cuCtxGetCurrent(pctx: *mut u8) -> i32 {
        if pctx.is_null() {
            return error::INVALID_VALUE;
        }
        match current() {
            Ok(context) => {
                give(pctx, context);
                0
            }
            Err(error) => error,
        }
    }

    pub unsafe fn cuCtxSetCurrent(ctx: u64) -> i32 {
        let now = LINES.memory();
        if CURRENT.try_with(Cell::get) == Ok(Some((now, ctx))) {
            return 0;
        }
        done!(wire::cuCtxSetCurrent(ctx));
        let _ = CURRENT.try_with(|current| current.set(Some((now, ctx))));
        0
    }

    pub unsafe fn cuCtxCreate_v4(pctx: *mut u8, params: *const u8, flags: u32, dev: i32) -> i32 {
        // CUctxCreateParams: an array, how many it has, and what makes it a client of another
        // context.
        if let &[affinity, count, client] = list::<u64>(params, 3) {
            if client == 0 && affinity != 0 {
                return wire::cuCtxCreate_v3(pctx, affinity as *const u8, count as i32, flags, dev);
            }
        }
        wire::cuCtxCreate_v4(pctx, params, flags, dev)
    }

    pub unsafe fn cuCtxDestroy_v2(ctx: u64) -> i32 {
        done!(wire::cuCtxDestroy_v2(ctx));
        gone(ctx);
        0
    }

    pub unsafe fn cuCtxDestroy(ctx: u64) -> i32 {
        done!(wire::cuCtxDestroy(ctx));
        gone(ctx);
        0
    }

    pub unsafe fn cuCtxDetach(ctx: u64) -> i32 {
        done!(wire::cuCtxDetach(ctx));
        // It may have been attached to more than once.
        let mut version = 0u32;
        if wire::cuCtxGetApiVersion(ctx, (&raw mut version).cast()) != 0 {
            gone(ctx);
        }
        0
    }

    pub unsafe fn cuDevicePrimaryCtxRetain(pctx: *mut u8, dev: i32) -> i32 {
        let mut context = 0u64;
        done!(wire::cuDevicePrimaryCtxRetain(
            (&raw mut context).cast(),
            dev
        ));
        kept().primary.insert(dev, context);
        give(pctx, context);
        0
    }

    pub unsafe fn cuDevicePrimaryCtxRelease_v2(dev: i32) -> i32 {
        done!(wire::cuDevicePrimaryCtxRelease_v2(dev));
        primary_gone(dev);
        0
    }

    pub unsafe fn cuDevicePrimaryCtxRelease(dev: i32) -> i32 {
        done!(wire::cuDevicePrimaryCtxRelease(dev));
        primary_gone(dev);
        0
    }

    pub unsafe fn cuDevicePrimaryCtxReset_v2(dev: i32) -> i32 {
        done!(wire::cuDevicePrimaryCtxReset_v2(dev));
        primary_gone(dev);
        0
    }

    pub unsafe fn cuDevicePrimaryCtxReset(dev: i32) -> i32 {
        done!(wire::cuDevicePrimaryCtxReset(dev));
        primary_gone(dev);
        0
    }
}
