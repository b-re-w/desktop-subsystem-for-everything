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

The kernel compiles and links for x86-64, starts on its own path and prints its version line, on
Windows and on Linux. The physical map of the kernel's own memory is written and has not run yet:
the kernel is to go through the start of its virtual memory, stop where it asks for the machine's
interrupt controller (`machine_init`), say so and end with code 64. Before that it prints how many
pages the host shows for it. "DSG kernel test" in `.github/workflows/` builds it on Linux and
starts it on Windows and on Linux with DSG's own program (`subsystems/dsg/host/kernel`).

Not written: interrupts and the timer, idle, other processors, the memory of guest processes,
giving free memory back to the host, and ARM64.

## Contents

- `revision`: the sources and tools, each at a commit.
- `build.sh`: `fetch`, `headers` and `kernel`. The kernel's own makefiles do the build; the
  script gives them Linux tools in place of Xcode's.
- `patches/`: changes to XNU's files, one topic each. They stay under XNU's licence, the Apple
  Public Source License 2.0. What they change is inside `#if CONFIG_HOSTED`, except what
  building outside macOS needs.
- `osfmk/hosted/`: the machine layer's own files (Apache-2.0): the entry, the start, the console,
  the interrupt flag, what the host shows of the kernel's memory, what it has back of it, and the
  cryptography's table.
- `crypto/`: the cryptography the kernel calls (see "Cryptography").
- `tools/`: the linker's front (`link.py`), the step from Mach-O to the image the host loads
  (`macho_to_elf.py`) and small stand-ins for macOS's tools.
- `tests/`: a test of `macho_to_elf.py`, and one of `crypto/` against other implementations.

## How the machine layer differs from a PC's

- **The processor's data.** On a PC the GS register leads to it. The host and the guest's
  programs use that register themselves, so here each kernel stack holds the pointer, at a
  place the stack pointer gives (`CPU_DATA()` in `osfmk/i386/cpu_data.h`).
- **Memory.** The host puts the kernel where it likes, and the kernel learns its addresses when it
  starts. Its page tables are a PC's, in its own memory, and the only record of what is where. No
  processor walks them in the host process: where a PC's kernel flushes a TLB, and where it has
  entered a page, the host is made to show what the tables say (`hosted_views_follow()`). Physical
  memory as a whole is where the host gave it, so what is reached through it needs no view.
- **Interrupts.** The interrupt flag is a field of the processor's data. The host sets bits in
  memory, and the kernel looks at them where it turns interrupts on.
- **Text is not written.** A `static_if` asks its key, where a PC's kernel rewrites its code.
- **The processor is the host's.** The kernel describes it from `CPUID` alone and reads no model
  specific register.

## Cryptography

XNU calls Apple's corecrypto. Its repository carries a part of it, 89 files in three folders
(`EXTERNAL_HEADERS/corecrypto`, `osfmk/corecrypto` and `osfmk/arm64/corecrypto`), and the rest is
a kernel extension that Apple does not publish. Every file of that part is under Apple's Internal
Use License, which does not allow it to be handed on. So `build.sh` deletes those folders from the
fetched source, and stops when a file of them is found.

`crypto/` is in its place:

- `include/corecrypto/`: headers with the names XNU includes. They were written from the code of XNU
  that calls them and declare what it calls.
- `*.c`: a thin layer that offers that interface with two libraries, fetched at pinned commits:
  BearSSL (MIT) for AES, DES, digests, HMAC, HMAC_DRBG and RSA, and Monocypher (BSD-2-Clause or
  CC0) for ChaCha20-Poly1305. Only their code for general registers is used.
- `osfmk/hosted/hosted_crypto.c`: the table that the kernel extension would register, and the
  random generator, whose seed is the host's random numbers.

An entry of the table that no file of XNU calls is not implemented: it stops the kernel and says
its name. NFS with Kerberos needs ciphertext stealing, which neither library has, so the NFS
server is left out. The licences of the kernel and of both libraries are put beside the kernel
(`out/licences`), and go wherever it goes.

## A compiler that knows types

XNU keeps types apart in its heap with three builtins that only Apple's clang has. The build
stops when the clang lacks them. `DSX_XNU_TYPES_NOT_KEPT_APART=1` builds without the protection,
for bringing the kernel up, and such a kernel says so when it starts. It must not run a guest's
programs. The real answer is a clang with the builtins.
