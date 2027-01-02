//! The heap of a program that lives long and has few addresses for its memory, on Android: the host process of a guest
//! process.
//!
//! The heap of Android's C library sets 8 GiB of addresses aside as it makes its first block, and ends the program
//! where there are none. The host process of a guest process has 16 MiB for itself, as all others are the guest's. So
//! that program's blocks come from the allocator that Rust itself brings to hosts with none (`dlmalloc`), which asks the
//! host for 64 KiB at a time and gives back what is free.

use dlmalloc::{Allocator, Dlmalloc};
use std::ptr::null_mut;
use std::sync::{Mutex, MutexGuard};

/// Pages of the host's, wherever it has room.
struct Pages;

// SAFETY: each mapping is a new one of this process's, and only the heap has it.
unsafe impl Allocator for Pages {
    fn alloc(&self, size: usize) -> (*mut u8, usize, u32) {
        // SAFETY: new private memory anywhere the host chooses.
        let at = unsafe {
            libc::mmap(
                null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        match at {
            libc::MAP_FAILED => (null_mut(), 0, 0),
            at => (at.cast(), size, 0),
        }
    }

    /// The heap copies instead: a mapping that grows would need a free run as long again.
    fn remap(&self, _at: *mut u8, _old: usize, _new: usize, _can_move: bool) -> *mut u8 {
        null_mut()
    }

    fn free_part(&self, at: *mut u8, old: usize, new: usize) -> bool {
        // SAFETY: the end of a mapping of the heap's, in which it has nothing.
        unsafe { libc::munmap(at.add(new).cast(), old - new) == 0 }
    }

    fn free(&self, at: *mut u8, size: usize) -> bool {
        // SAFETY: a mapping of the heap's, in which it has nothing.
        unsafe { libc::munmap(at.cast(), size) == 0 }
    }

    fn can_release_part(&self, _flags: u32) -> bool {
        true
    }

    fn allocates_zeros(&self) -> bool {
        true
    }

    fn page_size(&self) -> usize {
        // SAFETY: a plain question.
        unsafe { libc::sysconf(libc::_SC_PAGESIZE) as usize }
    }
}

static HEAP: Mutex<Dlmalloc<Pages>> = Mutex::new(Dlmalloc::new_with_allocator(Pages));

fn heap() -> MutexGuard<'static, Dlmalloc<Pages>> {
    HEAP.lock().unwrap_or_else(|held| held.into_inner())
}

/// What every block is aligned to.
const ALIGNED: usize = 2 * size_of::<usize>();

/// malloc() for C and, with more than [`ALIGNED`], what aligns. Null when there is no room.
pub fn take(size: usize, align: usize) -> *mut u8 {
    // SAFETY: an alignment that is a power of two, as those who ask check or know.
    unsafe { heap().malloc(size, align.max(ALIGNED)) }
}

/// calloc() for C.
pub fn take_zeros(count: usize, size: usize) -> *mut u8 {
    match count.checked_mul(size) {
        // SAFETY: as above.
        Some(size) => unsafe { heap().calloc(size, ALIGNED) },
        None => null_mut(),
    }
}

/// realloc() for C.
///
/// # Safety
///
/// `at` is null or a block of this heap, which is not the caller's any more unless this returns null.
pub unsafe fn resize(at: *mut u8, size: usize) -> *mut u8 {
    match at.is_null() {
        true => take(size, ALIGNED),
        // SAFETY: the caller's contract.
        false => unsafe { heap().c_realloc(at, size) },
    }
}

/// free() for C.
///
/// # Safety
///
/// `at` is null or a block of this heap, which is not the caller's any more.
pub unsafe fn let_go(at: *mut u8) {
    if !at.is_null() {
        // SAFETY: the caller's contract.
        unsafe { heap().c_free(at) }
    }
}

/// Has the program that says this once have this heap in place of its C library's, for what the library does too: Rust's
/// own blocks come from the C library's functions. These are all that bionic's `malloc_common.o` has and a static
/// program without a debugger of its heap asks for, so none of that is linked.
#[macro_export]
macro_rules! program_heap {
    () => {
        mod heap_for_c {
            use $crate::program_heap::{let_go, resize, take, take_zeros};

            #[no_mangle]
            extern "C" fn malloc(size: usize) -> *mut u8 {
                take(size, 0)
            }
            #[no_mangle]
            extern "C" fn calloc(count: usize, size: usize) -> *mut u8 {
                take_zeros(count, size)
            }
            #[no_mangle]
            unsafe extern "C" fn realloc(at: *mut u8, size: usize) -> *mut u8 {
                // SAFETY: the caller's contract is realloc()'s.
                unsafe { resize(at, size) }
            }
            #[no_mangle]
            unsafe extern "C" fn reallocarray(at: *mut u8, count: usize, size: usize) -> *mut u8 {
                match count.checked_mul(size) {
                    // SAFETY: as above.
                    Some(size) => unsafe { resize(at, size) },
                    None => std::ptr::null_mut(),
                }
            }
            #[no_mangle]
            unsafe extern "C" fn free(at: *mut u8) {
                // SAFETY: the caller's contract is free()'s.
                unsafe { let_go(at) }
            }
            #[no_mangle]
            extern "C" fn memalign(align: usize, size: usize) -> *mut u8 {
                take(size, align.next_power_of_two())
            }
            #[no_mangle]
            extern "C" fn aligned_alloc(align: usize, size: usize) -> *mut u8 {
                match align.is_power_of_two() {
                    true => take(size, align),
                    false => std::ptr::null_mut(),
                }
            }
            /// The numbers of the errors are EINVAL and ENOMEM.
            #[no_mangle]
            unsafe extern "C" fn posix_memalign(
                into: *mut *mut u8,
                align: usize,
                size: usize,
            ) -> i32 {
                if !align.is_power_of_two() || align % std::mem::size_of::<usize>() != 0 {
                    return 22;
                }
                let at = take(size, align);
                if at.is_null() {
                    return 12;
                }
                // SAFETY: the caller's contract: room for the address.
                unsafe { into.write(at) };
                0
            }
            /// No setting of this heap's: as the C library says for one it does not know.
            #[no_mangle]
            extern "C" fn mallopt(_setting: i32, _value: i32) -> i32 {
                0
            }
            /// Two settings of the heap that is not here, which the C library makes as it starts
            /// (`libc_init_common.cpp`): to fill each block with zeros or a pattern, and to keep room behind large
            /// ones. The first call would make that heap.
            #[no_mangle]
            extern "C" fn scudo_malloc_set_zero_contents(_zero: i32) {}
            #[no_mangle]
            extern "C" fn scudo_malloc_set_add_large_allocation_slack(_add: i32) {}
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heap of a program with 16 MiB of addresses: blocks of many sizes come and go, and keep what is in them.
    #[test]
    fn x_fr4_a_heap_of_pages_serves_in_few_addresses() {
        // SAFETY: each block is used inside its length and let go of once.
        unsafe {
            for round in 0..200usize {
                let blocks: Vec<_> = (1..40usize)
                    .map(|index| {
                        let size = index * 97 + round;
                        let at = take_zeros(size, 1);
                        assert!(!at.is_null() && at as usize % ALIGNED == 0);
                        assert_eq!((*at, *at.add(size - 1)), (0, 0));
                        at.write_bytes(index as u8, size);
                        (at, size, index as u8)
                    })
                    .collect();
                for (at, size, holds) in blocks {
                    let longer = resize(at, size * 2);
                    assert_eq!((*longer, *longer.add(size - 1)), (holds, holds));
                    let_go(longer);
                }
            }
            // What is large goes back to the host at once: 100 of 4 MiB would not fit otherwise.
            for _ in 0..100 {
                let at = take(4 << 20, 0);
                assert!(!at.is_null());
                let_go(at);
            }
            let page = take(10, 4096);
            assert_eq!(page as usize % 4096, 0);
            let_go(page);
            let_go(null_mut());
            assert!(take_zeros(usize::MAX, 2).is_null());
        }
    }
}
