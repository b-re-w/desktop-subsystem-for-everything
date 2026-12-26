//! Reads a tarball of a distribution's user space with the shared core's reader, and what DSL says in the
//! ones it writes: which services the user turned on.

use std::io::{self, Read, Seek, Write};

use dsl_base_protocol::files::{EXPORTED, TURNED_ON};
use dsx_files::image::tar::{self, Own};

use super::erofs::Writer;

const OWN: Own<'static> = Own {
    file: &[TURNED_ON],
    whole: &[EXPORTED],
};

/// What a tarball says beside its files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Whether DSL wrote it.
    pub is_exported: bool,
    /// The links and files by which the user of the exported distribution had turned services on: each
    /// one's path, and where a link leads.
    pub turned_on: Vec<(Vec<u8>, Vec<u8>)>,
}

impl From<tar::Found> for Found {
    fn from(found: tar::Found) -> Self {
        let turned_on = found.files.into_iter();
        Found {
            is_exported: !found.whole.is_empty(),
            turned_on: turned_on.map(|one| (one.path, one.target)).collect(),
        }
    }
}

/// Adds every file of the tarball `from` to `image`.
pub fn read<W: Write + Seek>(from: &mut dyn Read, image: &mut Writer<W>) -> io::Result<Found> {
    tar::read(from, OWN, image).map(Found::from)
}

/// Gives every file of the tarball `from` to `add`, in their order.
pub fn read_to(from: &mut dyn Read, add: &mut tar::Add<'_>) -> io::Result<Found> {
    tar::read_to(from, OWN, add).map(Found::from)
}
