//! An NTFS volume of files that are not on it.
//!
//! A guest's own file system reads this volume as it reads any disk. Nothing of it is written anywhere: what NTFS keeps
//! about its files is worked out for the part that is read, and what the files hold is read where they are. So a guest
//! has a disk with a whole system on it, and the host's disk has none of that twice.
//!
//! - [`tree`]: the files, as whoever has them tells of them.
//! - [`table`]: where each of them is on the volume, in one file that is made ahead. Nothing else is kept.
//! - [`rows`]: how that file is read where it is.
//! - [`letters`]: the large letter of each, for the order of names.
//! - [`volume`]: the bytes of the volume, for any place that is read.
//! - [`written`]: what a guest wrote, beside the bytes that its disk is made of.
//! - [`disk`]: a disk with the volume as its one partition.
//!
//! What NTFS looks like on a disk is not documented by its maker. What is here is out of the public descriptions of it.
//! Only the simplest forms are made: each file is in one piece, nothing is compressed, and a volume is as one that was
//! just formatted and has never been changed.
//!
//! What is left out, and who gives the files is told of: other streams of a file than its first one, extended
//! attributes, and links to other places.

mod attribute;
pub mod disk;
pub mod file;
mod index;
pub mod letters;
mod own;
mod plan;
pub mod rows;
pub mod table;
pub mod tree;
pub mod volume;
pub mod written;

/// The smallest part of the volume that has a number.
pub const CLUSTER: u64 = 4096;
/// What a disk is read by.
pub const SECTOR: u64 = 512;

fn units(text: &str) -> impl Iterator<Item = u8> + '_ {
    text.encode_utf16().flat_map(u16::to_le_bytes)
}
