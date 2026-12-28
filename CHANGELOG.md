# Changelog

## v0.0.1 (2026-12-28)

The first release of DSX, an early pre-release to look at and not to depend on. It was published as
it stood, without waiting for all of its tests. One subsystem runs apps: DSL, Desktop Subsystem for
Linux. Keep a copy of what matters to you: `dsl export` makes one of a distribution.

### What runs where

| Subsystem | In this release |
| --- | --- |
| DSL | Windows on x64, and Linux on x86_64 and ARM64. There are installers for macOS on Apple silicon and for Windows on ARM64 too, but nobody has seen a distribution start there yet. |
| DSW | No app runs, and there is no installer: its source is in this release. The real NT kernel starts on Windows x64, without a copy of Windows' files, as far as the sign-in screen of the guest, which nothing shows yet. |
| DSG | No app runs, and there is no installer: its source is in this release. The real XNU starts as a program of the host on Windows and Linux x86_64 and runs a first small program. |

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
- A distribution follows the host's time zone, also when it changes. `[time]` in `/etc/wsl.conf` or
  the settings turn that off.

### Not finished
- A test of this version's start without a connection failed on Linux ARM64 in one of its runs. That
  belongs to distributions that come in pieces instead of as a whole, which this release has turned
  off.
- The installers and programs are not signed, so the system warns that it does not know their
  publisher.
- DSL does not update itself: `dsl update` says so. Install a later version from its release. Your
  distributions stay.
- App windows, sound, shared folders, `\\dsx` and CUDA are in this release and have not been checked
  on enough real computers. CUDA has not been checked with an NVIDIA GPU.
- `docker run` takes longer than with Docker on the host itself.
