//! Makes the disk of a distribution's user space from the image its publisher made, on the
//! user's own computer: no host but Linux has a program for that, and none has to be installed.
//!
//! - [`erofs`]: writes the disk, a file system that nobody writes afterwards (the shared core's);
//! - [`tar`]: reads a user space that is a tarball;
//! - [`stores`]: has what container engines keep on a disk by itself;
//! - [`iso`]: finds a file in an installer's ISO;
//! - [`comes`]: the same disk of a squashfs, filled as it is read;
//! - [`layout`]: where that disk has each file, in a file beside it;
//! - [`packages`]: which package each file is of, and a disk that has them so;
//! - [`squashfs`]: reads the user space of a live system, as an installer copies it.
//!
//! Every file is the publisher's: its bytes, owner, mode, time, links and extended attributes.
//! What a reader does not know is an error, never left out.

pub mod comes;
pub mod iso;
pub mod layout;
pub mod packages;
pub mod squashfs;
pub mod stores;
pub mod tar;

pub use dsx_files::image::erofs;
pub(crate) use dsx_files::image::wrong;
