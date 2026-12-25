# XNU as a host process

This folder holds what the project writes so that the real XNU, the kernel of macOS, runs as
one host process: the machine layer for a host program, the changes to XNU's own files that
join it, and the build. The kernel above the machine layer (Mach, BSD, IOKit, the scheduler,
the VM and the VFS) is Apple's published source.

The source is not kept here. `build.sh` fetches the revision that `revision` names into
`.scratch/xnu/`, applies `patches/` and copies `osfmk/hosted/` into it. `revision` is the one
place that names what is fetched. It is macOS 26.5's kernel; the source of macOS 27's is not
public yet.

## Status

The first step is written and not yet built or run. It is to compile and link the kernel for
x86-64, start it on the kernel's own path and print its version line. It then stops at the first
question to the physical map (`pmap_free_pages`), says so and ends with code 64. "DSG kernel
test" in `.github/workflows/` builds it on Linux and requires that line on Windows and Linux.

Not written: the physical map, interrupts and the timer, idle, other processors, guest
processes, and ARM64.

## Contents

- `revision`: the sources and tools, each at a commit.
- `build.sh`: `fetch`, `headers` and `kernel`. The kernel's own makefiles do the build; the
  script gives them Linux tools in place of Xcode's.
- `patches/`: changes to XNU's files, one topic each. They stay under XNU's licence, the Apple
  Public Source License 2.0. What they change is inside `#if CONFIG_HOSTED`, except what
  building outside macOS needs.
- `osfmk/hosted/`: the machine layer's own files (Apache-2.0): the entry, the start, the console
  and the interrupt flag.
- `tools/`: the linker's front (`link.py`), the step from Mach-O to the image the host loads
  (`macho_to_elf.py`) and small stand-ins for macOS's tools.
- `tests/`: a test of `macho_to_elf.py`.

## How the machine layer differs from a PC's

- **The processor's data.** On a PC the GS register leads to it. The host and the guest's
  programs use that register themselves, so here each kernel stack holds the pointer, at a
  place the stack pointer gives (`CPU_DATA()` in `osfmk/i386/cpu_data.h`).
- **Interrupts.** The interrupt flag is a field of the processor's data. The host sets bits in
  memory, and the kernel looks at them where it turns interrupts on.
- **Text is not written.** A `static_if` asks its key, where a PC's kernel rewrites its code.
- **The processor is the host's.** The kernel describes it from `CPUID` alone and reads no model
  specific register.

## A compiler that knows types

XNU keeps types apart in its heap with three builtins that only Apple's clang has. The build
stops when the clang lacks them. `DSX_XNU_TYPES_NOT_KEPT_APART=1` builds without the protection,
for bringing the kernel up, and such a kernel says so when it starts. It must not run a guest's
programs. The real answer is a clang with the builtins.
