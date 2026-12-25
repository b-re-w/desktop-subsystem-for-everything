//! Has what container engines keep apart from a distribution's other files.
//!
//! The folders of [`STORES`] hold the layers of containers, which are no use in the disk of the publisher's
//! files: the kernel makes no container of layers that are in layers. So an import writes them to a disk of
//! their own, as [`USER_FILES`] with the folders that lead there. The guest copies that to the user's files
//! at the first start, as it does with the disk of a distribution of DSL's first builds.

use std::io::{self, Read, Seek, Write};

use dsl_base_protocol::files::{STORES, USER_FILES};

use super::erofs::{parts, About, Kind, Writer};

/// The two disks, as they are filled. `R` reads what was written to one.
pub struct Split<W, R> {
    system: Side<W, R>,
    stores: Side<W, R>,
    has_stores: bool,
}

/// One disk, and what reads it.
pub struct Side<W, R> {
    pub disk: Writer<W>,
    pub written: R,
}

/// Whether a path is that of one of the folders, or in one.
fn is_in_stores(path: &[u8]) -> io::Result<bool> {
    let path = parts(path)?;
    let is_in = |store: &str| {
        let mut path = path.iter();
        store
            .split('/')
            .all(|name| path.next().is_some_and(|own| own == name.as_bytes()))
    };
    Ok(STORES.iter().any(|(store, _)| is_in(store)))
}

fn on_disk(path: &[u8]) -> Vec<u8> {
    [USER_FILES.as_bytes(), b"/", path].concat()
}

impl<W: Write + Seek, R: Read + Seek> Split<W, R> {
    pub fn new(system: Side<W, R>, stores: Side<W, R>) -> Self {
        Split {
            system,
            stores,
            has_stores: false,
        }
    }

    /// As [`Writer::add`], to the disk that the file belongs to.
    pub fn add(&mut self, path: &[u8], about: About, kind: Kind<'_>) -> io::Result<()> {
        let is_store = is_in_stores(path)?;
        self.has_stores |= is_store;
        let at = match is_store {
            true => on_disk(path),
            false => path.to_vec(),
        };
        let (own, other) = match is_store {
            true => (&mut self.stores, &mut self.system),
            false => (&mut self.system, &mut self.stores),
        };
        let Kind::Same(target) = kind else {
            return own.disk.add(&at, about, kind);
        };
        let of_store = is_in_stores(target)?;
        let from = match of_store {
            true => on_disk(target),
            false => target.to_vec(),
        };
        if of_store == is_store {
            return own.disk.add(&at, about, Kind::Same(&from));
        }
        // No file has names on two disks. Each has its own then, as it is from one of these folders to
        // another in the distribution.
        (other.disk).copy_to(&from, &mut other.written, &mut own.disk, &at)
    }

    /// The disk of the distribution's other files, and that of these folders when there is any.
    pub fn end(mut self) -> io::Result<(Writer<W>, Option<Writer<W>>)> {
        if !self.has_stores {
            return Ok((self.system.disk, None));
        }
        // The folders that lead there are seen in place of the publisher's, so they are the same.
        for (store, _) in STORES {
            for (at, _) in store.match_indices('/').chain([(0, "")]) {
                let folder = &store.as_bytes()[..at];
                if let Some(about) = self.system.disk.folder_at(folder)? {
                    self.stores
                        .disk
                        .add(&on_disk(folder), about, Kind::Folder)?;
                }
            }
        }
        Ok((self.system.disk, Some(self.stores.disk)))
    }
}
