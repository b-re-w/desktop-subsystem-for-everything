//! The bytes of the volume, for any place that is read.

use std::io;

use dsx_files::bytes::Bytes;

use crate::attribute::RECORD;
use crate::index::BLOCK;
use crate::own;
use crate::table::{Table, What};
use crate::tree::Contents;
use crate::{CLUSTER, SECTOR};

pub struct Volume<C> {
    pub table: Table,
    pub contents: C,
}

/// Fills `into` with what is at `at` of something whose parts are `len` long and are made whole by `part`.
fn parts(at: u64, into: &mut [u8], len: usize, part: impl Fn(u64) -> Vec<u8>) {
    let (mut number, mut from) = (at / len as u64, (at % len as u64) as usize);
    let mut rest = into;
    while !rest.is_empty() {
        let bytes = part(number);
        let count = rest.len().min(len - from);
        let (now, later) = rest.split_at_mut(count);
        now.copy_from_slice(&bytes[from..from + count]);
        (number, from, rest) = (number + 1, 0, later);
    }
}

/// Fills `into`, which is empty, with what `bytes` have at `at`.
fn whole(at: u64, into: &mut [u8], bytes: &[u8]) {
    let from = usize::try_from(at).ok().and_then(|at| bytes.get(at..));
    for (into, byte) in into.iter_mut().zip(from.unwrap_or_default()) {
        *into = *byte;
    }
}

impl<C: Contents> Volume<C> {
    /// How long it is.
    pub fn len(&self) -> u64 {
        self.table.sectors() * SECTOR
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// What is at the byte `at`, in words.
    pub fn tells(&self, at: u64) -> String {
        let (what, first, _) = self.table.stretch(at / CLUSTER);
        let inside = at - first * CLUSTER;
        match what {
            None => "nothing".to_owned(),
            Some(What::File(index)) => {
                let path = self.table.path(self.table.file_at(index).0);
                format!("{path} from {inside:#x} on")
            }
            Some(What::Records) => format!("record {:#x}", inside / RECORD as u64),
            Some(what) => format!("{what:?} from {inside:#x} on"),
        }
    }

    fn fill(&self, what: What, at: u64, into: &mut [u8]) -> io::Result<()> {
        let table = &self.table;
        into.fill(0);
        match what {
            What::Boot => whole(at, into, &table.boot()),
            What::Records | What::Mirror => {
                parts(at, into, RECORD, |number| {
                    table.record(number as u32).to_vec()
                });
            }
            What::RecordsInUse => {
                let len = u64::from(table.records()) / 8;
                table.records_in_use(at, up_to(at, into, len));
            }
            What::Log => into.fill(0xFF),
            What::ClustersInUse => table.clusters_in_use(at, into),
            What::Letters => table.letters(at, into),
            What::Definitions => whole(at, into, &own::definitions()),
            What::Rights => table.read_rights(at, into),
            What::Blocks(list) => parts(at, into, BLOCK, |number| table.block(list, number)),
            What::BlocksInUse(list) => table.blocks_in_use(list, at, into),
            What::Attributes(of) => whole(at, into, &table.attributes_of(of)),
            What::File(index) => {
                let (which, len) = table.file_at(index);
                let there = up_to(at, into, len);
                if !there.is_empty() {
                    self.contents.read(table, which, at, there)?;
                }
            }
        }
        Ok(())
    }
}

/// The part of `into`, which begins at `at`, that is before `len`.
fn up_to(at: u64, into: &mut [u8], len: u64) -> &mut [u8] {
    let count = len.saturating_sub(at).min(into.len() as u64);
    &mut into[..count as usize]
}

impl<C: Contents> Bytes for Volume<C> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let end = at.checked_add(into.len() as u64);
        if end.is_none_or(|end| end > self.len()) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        // The first sector is there a second time, as the last one, which is in no cluster.
        let copy = self.len() - SECTOR;
        let (mut at, mut rest) = (at, into);
        while !rest.is_empty() {
            let (what, first, behind) = match at >= copy {
                true => (Some(What::Boot), copy, self.len()),
                false => {
                    let (what, first, behind) = self.table.stretch(at / CLUSTER);
                    let behind = behind.saturating_mul(CLUSTER).min(copy);
                    (what, first * CLUSTER, behind)
                }
            };
            let count = (behind - at).min(rest.len() as u64) as usize;
            let (now, later) = rest.split_at_mut(count);
            match what {
                Some(what) => self.fill(what, at - first, now)?,
                None => now.fill(0),
            }
            (at, rest) = (at + count as u64, later);
        }
        Ok(())
    }
}
