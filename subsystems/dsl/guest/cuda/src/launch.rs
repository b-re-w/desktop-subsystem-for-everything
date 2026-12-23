//! Kernels and their arguments.
//!
//! A program gives a kernel's arguments as addresses of their values. Only the driver knows how
//! long each is, so that is asked once for a kernel, and from then on a launch is a few hundred
//! bytes in the ring.

use crate::{error, give, list, wire, LINES};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

/// Where a kernel's arguments lie: the place and the size of each, by turns.
type Layout = Arc<[u32]>;

struct Layouts {
    /// Which state of the functions they are from.
    of: u64,
    layouts: BTreeMap<u64, Layout>,
}

static LAYOUTS: RwLock<Layouts> = RwLock::new(Layouts {
    of: 0,
    layouts: BTreeMap::new(),
});

fn layout(f: u64) -> Result<Layout, i32> {
    let now = LINES.functions();
    {
        let known = LAYOUTS.read().unwrap_or_else(|held| held.into_inner());
        if known.of == now {
            if let Some(layout) = known.layouts.get(&f) {
                return Ok(Arc::clone(layout));
            }
        }
    }
    let mut places = vec![0u32; 128];
    loop {
        let mut count = 0u32;
        // SAFETY: room for as many numbers, and a word.
        let result = unsafe {
            wire::layout(
                f,
                places.as_mut_ptr().cast(),
                places.len(),
                (&raw mut count).cast(),
            )
        };
        if result != 0 {
            return Err(result);
        }
        let whole = count as usize <= places.len();
        places.resize(count as usize, 0);
        if whole {
            break;
        }
    }
    let layout: Layout = places.into();
    let mut known = LAYOUTS.write().unwrap_or_else(|held| held.into_inner());
    if known.of != now {
        known.of = now;
        known.layouts.clear();
    }
    known.layouts.insert(f, Arc::clone(&layout));
    Ok(layout)
}

/// Calls `then` with a kernel's arguments, one behind the other as the kernel has them.
///
/// # Safety
///
/// `parameters` is null or has the address of each argument, and `extra` is null or the list
/// `cuLaunchKernel` takes instead.
pub unsafe fn with_arguments<T>(
    f: u64,
    parameters: u64,
    extra: u64,
    then: impl FnOnce(&[u8]) -> T,
) -> Result<T, i32> {
    // SAFETY: the caller's contract.
    unsafe {
        if parameters == 0 && extra != 0 {
            /// `CU_LAUNCH_PARAM_BUFFER_POINTER` and `CU_LAUNCH_PARAM_BUFFER_SIZE`, each before
            /// its value; 0 ends the list.
            const BUFFER: u64 = 1;
            const SIZE: u64 = 2;
            let (mut buffer, mut size) = (std::ptr::null(), 0);
            let mut at = extra as *const u64;
            loop {
                match at.read() {
                    0 => break,
                    BUFFER => buffer = at.add(1).read() as *const u8,
                    SIZE => size = (at.add(1).read() as *const usize).read(),
                    _ => return Err(error::INVALID_VALUE),
                }
                at = at.add(2);
            }
            return Ok(then(list::<u8>(buffer, size)));
        }
        let layout = layout(f)?;
        let count = layout.len() / 2;
        let parameters = list::<*const u8>(parameters as *const u8, count);
        if parameters.len() != count {
            return Err(error::INVALID_VALUE);
        }
        let end = |place: &[u32]| (place[0] + place[1]) as usize;
        let size = layout.chunks_exact(2).map(end).max().unwrap_or(0);
        // A driver takes 4 KiB of arguments, and newer ones more.
        let (mut few, mut many) = ([0u8; 512], Vec::new());
        let whole = if size <= few.len() {
            &mut few[..size]
        } else {
            many.resize(size, 0);
            &mut many[..]
        };
        for (place, &from) in layout.chunks_exact(2).zip(parameters) {
            let to = &mut whole[place[0] as usize..end(place)];
            if from.is_null() {
                return Err(error::INVALID_VALUE);
            }
            std::ptr::copy_nonoverlapping(from, to.as_mut_ptr(), to.len());
        }
        Ok(then(whole))
    }
}

/// The addresses of each argument in `whole`, as [`with_arguments`] made it.
pub fn addresses(f: u64, whole: &[u8]) -> Result<Vec<u64>, i32> {
    let layout = layout(f)?;
    let each = layout.chunks_exact(2).map(|place| {
        let from = whole.get(place[0] as usize..)?;
        Some(from.as_ptr() as u64)
    });
    each.collect::<Option<_>>().ok_or(error::INVALID_VALUE)
}

/// How [`wire::launch`] is meant.
mod how {
    pub const PLAIN: u32 = 0;
    pub const WITH_ATTRIBUTES: u32 = 1;
    pub const TOGETHER: u32 = 2;
}

/// What `CUlaunchConfig` says beside the attributes.
struct Config {
    /// The grid, a block, and the bytes of shared memory.
    shape: [u32; 7],
    stream: u64,
    attributes: u64,
    count: u32,
}

impl Config {
    /// # Safety
    ///
    /// `at` is null or has a `CUlaunchConfig`.
    unsafe fn read(at: u64) -> Result<Self, i32> {
        if at == 0 {
            return Err(error::INVALID_VALUE);
        }
        // SAFETY: the caller's contract.
        unsafe {
            Ok(Self {
                shape: (at as *const [u32; 7]).read_unaligned(),
                stream: ((at + 32) as *const u64).read_unaligned(),
                attributes: ((at + 40) as *const u64).read_unaligned(),
                count: ((at + 48) as *const u32).read_unaligned(),
            })
        }
    }

    /// # Safety
    ///
    /// The attributes are there, and the arguments as for [`with_arguments`].
    unsafe fn launch(&self, f: u64, how: u32, own: bool, parameters: u64, extra: u64) -> i32 {
        // SAFETY: the caller's contract.
        let launched = unsafe {
            with_arguments(f, parameters, extra, |arguments| {
                wire::launch(
                    f,
                    self.shape.as_ptr().cast(),
                    self.stream,
                    how,
                    u32::from(own),
                    self.attributes as *const u8,
                    self.count,
                    arguments.as_ptr(),
                    arguments.len(),
                )
            })
        };
        launched.unwrap_or_else(|error| error)
    }
}

/// The exported functions.
#[allow(
    non_snake_case,
    clippy::missing_safety_doc,
    clippy::too_many_arguments,
    unsafe_op_in_unsafe_fn
)]
pub mod exports {
    use super::*;

    pub unsafe fn cuLaunchKernel(
        f: u64,
        gridDimX: u32,
        gridDimY: u32,
        gridDimZ: u32,
        blockDimX: u32,
        blockDimY: u32,
        blockDimZ: u32,
        sharedMemBytes: u32,
        hStream: u64,
        kernelParams: u64,
        extra: u64,
        own: bool,
    ) -> i32 {
        let config = Config {
            shape: [
                gridDimX,
                gridDimY,
                gridDimZ,
                blockDimX,
                blockDimY,
                blockDimZ,
                sharedMemBytes,
            ],
            stream: hStream,
            attributes: 0,
            count: 0,
        };
        config.launch(f, how::PLAIN, own, kernelParams, extra)
    }

    pub unsafe fn cuLaunchKernelEx(
        config: u64,
        f: u64,
        kernelParams: u64,
        extra: u64,
        own: bool,
    ) -> i32 {
        match Config::read(config) {
            Ok(config) => config.launch(f, how::WITH_ATTRIBUTES, own, kernelParams, extra),
            Err(error) => error,
        }
    }

    pub unsafe fn cuLaunchCooperativeKernel(
        f: u64,
        gridDimX: u32,
        gridDimY: u32,
        gridDimZ: u32,
        blockDimX: u32,
        blockDimY: u32,
        blockDimZ: u32,
        sharedMemBytes: u32,
        hStream: u64,
        kernelParams: u64,
        own: bool,
    ) -> i32 {
        let config = Config {
            shape: [
                gridDimX,
                gridDimY,
                gridDimZ,
                blockDimX,
                blockDimY,
                blockDimZ,
                sharedMemBytes,
            ],
            stream: hStream,
            attributes: 0,
            count: 0,
        };
        config.launch(f, how::TOGETHER, own, kernelParams, 0)
    }

    unsafe fn clusters(which: u32, to: u64, f: u64, config: u64) -> i32 {
        match Config::read(config) {
            Ok(config) => {
                let mut found = 0i32;
                let result = wire::clusters(
                    which,
                    (&raw mut found).cast(),
                    f,
                    config.shape.as_ptr().cast(),
                    config.attributes as *const u8,
                    config.count,
                );
                if result == 0 {
                    give(to as *mut u8, found);
                }
                result
            }
            Err(error) => error,
        }
    }

    pub unsafe fn cuOccupancyMaxPotentialClusterSize(
        clusterSize: u64,
        func: u64,
        config: u64,
    ) -> i32 {
        clusters(0, clusterSize, func, config)
    }

    pub unsafe fn cuOccupancyMaxActiveClusters(numClusters: u64, func: u64, config: u64) -> i32 {
        clusters(1, numClusters, func, config)
    }
}
