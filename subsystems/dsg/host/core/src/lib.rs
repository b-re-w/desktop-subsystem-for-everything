//! DSG's host side: the command `dsg`, which opens a shell of the guest in the terminal it is in, and the
//! service that runs the guest's kernel for as long as a shell is open.
//!
//! One service runs for each user, started by the first shell. The guest's first process connects to it
//! (`dsg-guest-protocol`), and each shell has a connection of its own that the service passes on as it is.

pub mod first_user;
pub mod places;
pub mod service;
pub mod shells;
pub mod starting;
