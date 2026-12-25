//! Makes the disk of a distribution's user space from the image its publisher made, on the
//! user's own computer: no host but Linux has a program for that, and none has to be installed.
//!
//! - [`erofs`]: writes the disk, a file system that nobody writes afterwards;
//! - [`tar`]: reads a user space that is a tarball;
//! - [`tar_writer`]: the headers of the tarball that a distribution is exported to;
//! - [`stores`]: has what container engines keep on a disk by itself;
//! - [`iso`]: finds a file in an installer's ISO;
//! - [`squashfs`]: reads the user space of a live system, as an installer copies it.
//!
//! Every file is the publisher's: its bytes, owner, mode, time, links and extended attributes.
//! What a reader does not know is an error, never left out.

pub mod erofs;
pub mod iso;
pub mod squashfs;
pub mod stores;
pub mod tar;
mod tar_marks;
pub mod tar_writer;

use std::io;

/// An error about an image that is not what it should be.
pub(crate) fn wrong(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}
