//! Disks on Android: the files of images alone. Android's own policy opens no block device for an app, and
//! nobody there opens one for it, so none is offered and each is refused with that reason.

use std::fs::File;

use super::Held;

#[path = "host_disk_image.linux.rs"]
mod image;
pub(super) use image::open_image;

const NONE: &str = "Android gives no app a disk of the device: use the file of an image";

/// Nothing is a device to an app: what a user names is a file.
pub(super) fn device(_name: &str) -> Option<String> {
    None
}

pub fn check(_name: &str) -> std::result::Result<(), String> {
    Err(NONE.to_owned())
}

pub fn open_device(_name: &str) -> std::result::Result<Held, String> {
    Err(NONE.to_owned())
}

pub(super) fn let_go(_disk: &File) {}
