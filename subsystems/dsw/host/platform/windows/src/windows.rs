//! One window of the host's for each window of the guest's apps.
//!
//! The kernel's process (`dsw-kernel`) has what the guest says of its windows, and the memory that their pictures are in.
//! It starts the window manager (`dsw-wm`, [`manager`]) with the first window, which has a program for the windows of each
//! app (`dsw-app-window`, [`app_window`]). The windows are those of the shared window layer, and so are their numbers,
//! places and pictures ([`dsx_window::guest_tasks`], [`dsx_window::lent_pictures`]). DSW says how its own look
//! ([`model`]) and go by ([`names`]).

pub mod app_window;
pub mod manager;
pub mod model;
pub mod names;
