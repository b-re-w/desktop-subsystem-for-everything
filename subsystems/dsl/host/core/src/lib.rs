//! DSL's host side: its distributions, its one kernel process, and the service that runs them.
//!
//! - [`blank_disk`]: a distribution's disk for what changes, before its first start.
//! - [`channels`]: the places where DSL's programs and the guest reach the service.
//! - [`choosing`]: which distribution is meant when none is named.
//! - [`command_line`]: a command for the guest's shell, as it was typed.
//! - [`commands`]: what the `dsl` command does with one distribution.
//! - [`container`]: the container of the host that the user's kernel runs in.
//! - [`control`]: what the guest's first program says to the service.
//! - `cuda`: CUDA on the host's GPU, where the host has it (Windows and Linux).
//! - [`disk_use`]: how much of the host's disk a distribution takes.
//! - [`distros`]: the distributions DSL offers and the ones a user installed.
//! - [`fetch`]: downloads a publisher's image, and what DSL updates itself from.
//! - [`idle`]: when nobody uses the host, as the host says it.
//! - [`image`]: makes a distribution's disk from its publisher's image, on any host.
//! - [`install`]: installs and removes distributions, whole or not at all.
//! - [`integration`]: the guest's apps, sound and files on the host, and the host's in the guest.
//! - [`kernel`]: how the one kernel process starts, with every distribution.
//! - [`layout`]: what is where in the folder of a user's state.
//! - [`leaving`]: what DSL takes back from a user when it is removed from the computer.
//! - [`lock`]: a file that one process at a time holds.
//! - [`log`]: where the service, which has no terminal, says what went wrong.
//! - [`own_settings`]: the settings of each distribution, as WSL has them in `/etc/wsl.conf`.
//! - [`parts`]: where DSL's other parts (windows, integration, CUDA) join the service.
//! - [`places`]: where DSL keeps a user's state on this host.
//! - [`ports`]: the distributions' ports at the host's `localhost`.
//! - [`power`]: starts and ends each distribution while the others go on.
//! - [`running`]: one service and one kernel for each user at a time.
//! - [`service`]: the service's answers to DSL's other programs.
//! - [`session`]: what the service knows of the user's guest.
//! - [`session_end`]: the user signs out, which shuts the guest down.
//! - [`settings`]: what the settings app shows of DSL.
//! - [`shells`]: the shells of the host's terminals in the guest.
//! - [`starting`]: reaching the service, and starting it when it does not run.
//! - [`terminal_profiles`]: a profile for each distribution in the host's terminal program.
//! - [`units`]: what DSL puts into a running distribution without changing its files.
//! - [`update`]: finds a newer DSL, checks it and has it installed.
//! - [`updating`]: whether setup is replacing or removing DSL.
//! - [`versions`]: which DSL, kernel and distributions are installed.
//! - [`windows`]: the distributions' app windows as windows of the host.
//! - [`wsl`]: DSL beside WSL, which it never touches.

pub mod blank_disk;
pub mod channels;
pub mod choosing;
pub mod command_line;
pub mod commands;
pub mod container;
pub mod control;
#[cfg(any(windows, target_os = "linux"))]
pub mod cuda;
pub mod disk_use;
pub mod distros;
pub mod fetch;
pub mod idle;
pub mod image;
pub mod install;
pub mod integration;
pub mod kernel;
pub mod layout;
pub mod leaving;
pub mod lock;
pub mod log;
pub mod own_settings;
pub mod parts;
#[cfg_attr(windows, path = "places.mingw.rs")]
#[cfg_attr(target_os = "linux", path = "places.linux.rs")]
#[cfg_attr(target_os = "macos", path = "places.macos.rs")]
pub mod places;
pub mod ports;
pub mod power;
pub mod running;
pub mod service;
pub mod session;
pub mod session_end;
pub mod settings;
pub mod shells;
pub mod starting;
pub mod terminal_profiles;
pub mod units;
pub mod update;
pub mod updating;
pub mod versions;
pub mod windows;
pub mod wsl;
