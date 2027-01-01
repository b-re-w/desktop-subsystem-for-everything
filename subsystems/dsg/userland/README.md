# DSG's user space: the lowest layer

This folder builds, on Linux and from published sources alone, what every program for macOS on x86_64
stands on: the dynamic linker `dyld`, `libSystem` with its members, the C++ library, `libobjc`, and a
first program that writes one line. The versions are those of macOS 26.5, whose kernel
`dsx/kernel/xnu/` builds. No Mac, no Xcode and no SDK takes part.

Status: being brought up on the kernel. `dsx/kernel/xnu/README.md` says how far it is.

## Building

```
uv run --no-project python subsystems/dsg/userland/build.py check
```

It needs an x86_64 Linux with what `dsx/kernel/xnu/build.sh` needs (clang, lld and LLVM 20, tcsh,
bison, flex, m4, unifdef, perl, gawk) and `rpcgen`. The first lines of `build.py` say what each stage
does and where the files go. A library that fails does not stop the others: `out/summary.txt` names
every file that did not compile and every name that is missing. The workflow
`.github/workflows/test-dsg-userland.yml` runs it by hand on GitHub.

## What is in this folder

- `revision`: every source, with its commit. What the kernel's folder already pins (XNU, libdispatch,
  libpthread, the interface generator mig) is taken from `dsx/kernel/xnu/revision`.
- `tools/headers.py`: makes the headers programs are compiled against, as the projects' own install
  scripts do.
- `tools/libraries.py`: the files and the settings of each library. The lists of files are read from
  each project's own Xcode project (`tools/pbxproj.py`), so a new version brings its own.
- `tools/macho.py`: makes dyld's kind of file of a linked program, which lld cannot.
- `tools/check.py`: checks the finished files without starting them.
- `tools/licences.py`: writes the licences of every source, and the notices its files carry, into
  `out/licences`. They go wherever the files go.
- `include/`, `lib/`: this repository's own headers and small libraries, for what Apple does not
  publish.
- `undefined.txt`: names a library is linked with although nothing defines them.
- `hello/`: the first program that goes through dyld and libSystem.
- `init/`: the first process, in launchd's place. It starts the program that the kernel's command line
  names (`dsg.run=<path>`) and halts the kernel when that is over.
- `init/shells.c`: the shells of the host's terminals, which the first process starts in DSG. What it
  says with the host is in `../protocol/`, whose `c_codec.py` makes the C side of it.
- `etc/`, `tools/system.py`: the files and folders of the system beside what is built, and the step
  that makes the volume of it that the kernel has as its root.

Changes to Apple's files are in [`patches/`](../../../patches/README.md), which also says what may not
be used of Apple's published sources.

## Which source each library is from

| Library | Source |
|---|---|
| `dyld`, `libdyld` | dyld |
| `libsystem_kernel` | `libsyscall` of XNU, with the calls' stubs made from the kernel's own list |
| `libsystem_platform`, `libsystem_pthread`, `libsystem_malloc` | the projects of the same name |
| `libsystem_c`, `libsystem_darwin`, `libsystem_collections` | Libc |
| `libsystem_info`, `libcopyfile`, `libremovefile`, `libmacho`, `libsystem_blocks`, `libdispatch` | Libinfo, copyfile, removefile, cctools, libclosure, libdispatch |
| `libobjc` | objc4 |
| `libc++`, `libc++abi`, `libunwind`, `libcompiler_rt` | LLVM |
| `libsystem_m` | openlibm, with macOS's own forms of `fenv.h` and the classification functions from `lib/`. Of Apple's Libm only four headers are used: most of its files for Intel name no licence |
| `libncurses` | ncurses, with the descriptions of the terminals that a host's terminal program says it is |
| `zsh`, which is `sh` too | zsh, without the functions that are under the GPL |
| the tools | file_cmds, shell_cmds, text_cmds and adv_cmds. `tools/programs.py` says which, and that `df` and `wc` have libxo in them |
| `libxpc`, `libsystem_trace`, `libsystem_notify`, `libsystem_asl`, `libsystem_sandbox`, `libsystem_configuration`, `libsystem_sanitizers` | `lib/`: they start, and answer that the service is not there |
| `libcorecrypto` | `lib/crypto.c`: the names that are called, over the digests of BearSSL, which the kernel's cryptography is too. The random numbers are the kernel's |

`libSystem` on macOS has further members. `NOT_MADE` in `tools/libraries.py` lists them, each with the
reason.

## What differs from macOS

- What the environment may change in dyld (`DYLD_INSERT_LIBRARIES` and the rest) is decided on macOS by
  a kernel extension that is not published. `lib/dyld_policy.c` decides it from the kernel's code
  signing state: a program that changed its user, or that its signature restricts, gets nothing. That
  this is what macOS does in every case is a guess.
- `syslog(3)` writes nowhere, `os_log(3)` writes nothing, and `notify(3)` answers that its server is
  not there.
- Host names are looked up in `/etc/hosts` alone.
