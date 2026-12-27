# Changelog

## v0.0.1 (draft, not released)

The first release of DSX, a pre-release. It has one subsystem that runs apps: DSL, Desktop
Subsystem for Linux.

### What runs where

| Subsystem | In this release |
| --- | --- |
| DSL | Windows on x64, and Linux on x86_64 and ARM64. The installers for macOS and for Windows on ARM64 are not in it: nobody has seen a distribution start there yet. |
| DSW | No app runs, and there is no installer. DSW runs Windows apps on the real NT kernel, and that kernel does not start yet. |
| DSG | No app runs, and there is no installer. The real XNU starts as a program of the host and stops before its first program. |

### DSL
- Ubuntu Server 26.04 LTS or 24.04 LTS on a real Linux kernel that runs as a program of your
  computer, without a virtual machine. Zorin OS Core can be added on x86_64. Each is downloaded from
  its publisher when you install it.
- `dsl install`, `dsl shell`, `dsl start`, `dsl stop` and `dsl status`, for several distributions
  side by side, each with its own default user, settings and size limit.
- `apt` and the network work, the services you turn on start again with the distribution, and Docker
  runs from the distribution's own packages.
- A server in a distribution answers at the host's `localhost`, and `dsl port` turns a port off or
  gives it another number.
- What you write in a distribution is in files of the host, so there is no virtual disk that only
  grows. `dsl export`, `dsl import` and `dsl move` copy a distribution and take it elsewhere, and
  `dsl import` also reads what WSL exported.
- On Windows, a program of Windows starts from the distribution's shell.
- Apps with a window open in windows of the host. They draw without the GPU on Windows.
- One settings app, on each host.

### Not finished
- The installers and programs are not signed, so the system warns that it does not know their
  publisher.
- DSL does not update itself: `dsl update` says so. Install a later version from its release. Your
  distributions stay.
- App windows, sound, shared folders, `\\dsx` and CUDA are in this release and have not been checked
  on enough real computers. CUDA has not been checked with an NVIDIA GPU.
- `docker run` takes longer than with Docker on the host itself.
