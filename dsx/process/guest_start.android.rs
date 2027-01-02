//! The first instructions of the program of a guest process on Android.
//!
//! That program is static, as nothing but itself may be in the process, and position-independent, as it moves itself
//! into the host's pages of the process ([`super`]). Whoever starts such a program leaves its relocations to itself:
//! the places in it that hold an address, which depends on where the program is. Linux's C libraries fill them in as
//! they start. Android's does not in a static program (its dynamic linker does that for every other), and ends at the
//! first address it reads. So this fills them in, and goes on to where the C library starts (`_start`).
//!
//! It runs each time the program starts: as the host placed it, and as it placed itself.

use std::arch::global_asm;
use std::ffi::c_void;

/// One entry of the program's dynamic section.
#[repr(C)]
struct Dynamic {
    what: u64,
    value: u64,
}

/// One relocation: where, its kind in the low half of the second word, and what the place is to hold.
#[repr(C)]
struct Relocation {
    at: u64,
    kind: u64,
    holds: u64,
}

const END: u64 = 0;
const RELOCATIONS: u64 = 7;
const RELOCATIONS_LEN: u64 = 8;
/// Relocations that only add the program's address, packed (`DT_RELR`, `DT_RELRSZ`).
const PACKED: u64 = 36;
const PACKED_LEN: u64 = 35;

/// The kinds that a program with no other library has: the program's address and a number, and the same as the address
/// of a function that says the address of the one that suits the processor.
#[cfg(target_arch = "x86_64")]
const KINDS: [u64; 2] = [8, 37];
#[cfg(target_arch = "aarch64")]
const KINDS: [u64; 2] = [1027, 1032];

// The stack is as the host's kernel made it, and `_start` gets it so. The first argument is where the program's first
// byte is, from which its own addresses count; the second its dynamic section, and the third that stack.
#[cfg(target_arch = "x86_64")]
global_asm!(
    ".pushsection .text.dsx_android_start, \"ax\", @progbits",
    ".globl dsx_android_start",
    ".type dsx_android_start, @function",
    ".hidden __ehdr_start",
    ".hidden _DYNAMIC",
    "dsx_android_start:",
    "xor ebp, ebp",
    "mov rbx, rsp",
    "lea rdi, [rip + __ehdr_start]",
    "lea rsi, [rip + _DYNAMIC]",
    "mov rdx, rsp",
    "and rsp, -16",
    "call {relocate}",
    "mov rsp, rbx",
    "xor edx, edx",
    "jmp _start",
    ".size dsx_android_start, . - dsx_android_start",
    ".popsection",
    relocate = sym relocate,
);
#[cfg(target_arch = "aarch64")]
global_asm!(
    ".pushsection .text.dsx_android_start, \"ax\", @progbits",
    ".globl dsx_android_start",
    ".type dsx_android_start, @function",
    ".hidden __ehdr_start",
    ".hidden _DYNAMIC",
    "dsx_android_start:",
    "mov x29, xzr",
    "mov x30, xzr",
    "adrp x0, __ehdr_start",
    "add x0, x0, :lo12:__ehdr_start",
    "adrp x1, _DYNAMIC",
    "add x1, x1, :lo12:_DYNAMIC",
    "mov x2, sp",
    "bl {relocate}",
    "mov x0, xzr",
    "mov x30, xzr",
    "b _start",
    ".size dsx_android_start, . - dsx_android_start",
    ".popsection",
    relocate = sym relocate,
);

/// Fills in every place of the program at `base` that depends on where the program is.
///
/// Nothing that it uses may need that itself, so it calls no function of a library and reads no address that the program
/// holds.
unsafe extern "C" fn relocate(base: u64, mut dynamic: *const Dynamic, stack: *const u64) {
    let (mut whole, mut packed) = ((0, 0), (0, 0));
    // SAFETY: the linker ends the section with an entry of nothing. Everything below is where the linker says it is, in
    // the program itself, which has a thread and no code of a library running yet.
    unsafe {
        while (*dynamic).what != END {
            let value = (*dynamic).value;
            match (*dynamic).what {
                RELOCATIONS => whole.0 = value,
                RELOCATIONS_LEN => whole.1 = value,
                PACKED => packed.0 = value,
                PACKED_LEN => packed.1 = value,
                _ => {}
            }
            dynamic = dynamic.add(1);
        }
        unpack((base + packed.0) as *const u64, packed.1 / 8, base);
        let places = (base + whole.0) as *const Relocation;
        let count = whole.1 / size_of::<Relocation>() as u64;
        // Those that ask a function last: it may read what the others fill in.
        for asks in [false, true] {
            let mut index = 0;
            while index < count {
                let place = places.add(index as usize);
                index += 1;
                let kind = (*place).kind & 0xffff_ffff;
                if kind != KINDS[usize::from(asks)] {
                    continue;
                }
                let holds = base.wrapping_add((*place).holds);
                let holds = if asks { chosen(holds, stack) } else { holds };
                ((base + (*place).at) as *mut u64).write(holds);
            }
        }
    }
}

/// Fills in `count` words of packed relocations at `words`. An even one is a place. An odd one says with its other 63
/// bits which of the 63 words behind the last place are places too.
unsafe fn unpack(words: *const u64, count: u64, base: u64) {
    let mut next = std::ptr::null_mut::<u64>();
    let mut index = 0;
    while index < count {
        // SAFETY: as in `relocate`.
        unsafe {
            let word = *words.add(index as usize);
            index += 1;
            if word & 1 == 0 {
                next = (base + word) as *mut u64;
                next.write(next.read().wrapping_add(base));
                next = next.add(1);
                continue;
            }
            let mut at = next;
            let mut rest = word >> 1;
            while rest != 0 {
                if rest & 1 != 0 {
                    at.write(at.read().wrapping_add(base));
                }
                at = at.add(1);
                rest >>= 1;
            }
            next = next.add(63);
        }
    }
}

/// What the function at `asked` says. It takes nothing on x86-64. On ARM64 it takes what the host's kernel says of the
/// processor, as Android's C library gives it (`bionic_call_ifunc_resolver.cpp`).
unsafe fn chosen(asked: u64, stack: *const u64) -> u64 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: a function of the program's, in the C library's own code, for this alone.
    unsafe {
        let _ = stack;
        let ask: extern "C" fn() -> *const c_void = std::mem::transmute(asked as usize);
        ask() as u64
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: as above. The stack has how many arguments there are, them, the environment and the auxiliary vector, each
    // of which ends with a word of zero.
    unsafe {
        #[repr(C)]
        struct Processor {
            size: u64,
            known: [u64; 2],
        }
        const MORE: u64 = 1 << 62;
        let mut at = stack.add(*stack as usize + 2);
        while *at != 0 {
            at = at.add(1);
        }
        at = at.add(1);
        let mut processor = Processor {
            size: size_of::<Processor>() as u64,
            known: [0; 2],
        };
        while *at != 0 {
            match *at {
                libc::AT_HWCAP => processor.known[0] = *at.add(1),
                libc::AT_HWCAP2 => processor.known[1] = *at.add(1),
                _ => {}
            }
            at = at.add(2);
        }
        let ask: extern "C" fn(u64, *const Processor) -> *const c_void =
            std::mem::transmute(asked as usize);
        ask(processor.known[0] | MORE, &processor) as u64
    }
}
