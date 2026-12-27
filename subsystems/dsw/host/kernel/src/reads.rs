//! Which fields of a structure the kernel reads and writes, and where it first does: for whoever looks for what
//! it takes from the structures that it is handed. The pages of the structure are taken from the processor, so
//! every touch of them is told of.

use std::collections::{BTreeMap, HashSet};

use dsw_nt::space::{self, KERNEL};
use dsw_nt::start::{Ready, Touch};
use dsw_nt::symbols::{names, Symbols};
use dsx_memory::Pool;

use crate::stopped::{address, tables};

struct Structure {
    asked: String,
    /// Where it is in memory.
    at: u64,
    len: u64,
    fields: BTreeMap<u64, String>,
}

pub struct Reads {
    structures: Vec<Structure>,
    /// The kernel's places with names, in their order.
    names: Vec<(u64, String)>,
    told: HashSet<(u64, bool)>,
}

impl Reads {
    pub fn new(ready: &Ready, symbols: &[u8], memory: &Pool, asked: &[String]) -> Self {
        let mut names: Vec<_> = (ready.linked.libraries.first().into_iter())
            .flat_map(|kernel| {
                let all = names(symbols, &kernel.sections).into_iter();
                all.map(|(place, name)| (kernel.base + u64::from(place), name))
            })
            .collect();
        names.sort();
        let read = |at: u64| space::read(memory, tables(ready)?, at);
        let known = Symbols::read(symbols).ok();
        let structure = |asked: &String| {
            let (place, name) = asked.split_once(':')?;
            let at = address(ready, symbols, &read, place)?.checked_sub(KERNEL)?;
            let layout = known.as_ref()?.layout(name).ok()?;
            let mut fields = BTreeMap::new();
            for (name, place) in &layout.fields {
                fields.entry(*place as u64).or_insert(name.clone());
            }
            Some(Structure {
                asked: asked.clone(),
                at,
                len: layout.len as u64,
                fields,
            })
        };
        let mut structures = Vec::new();
        for one in asked {
            match structure(one) {
                Some(found) => structures.push(found),
                None => println!("{one}: there is no such place or structure to look at"),
            }
        }
        Self {
            structures,
            names,
            told: HashSet::new(),
        }
    }

    /// The stretches of memory that are looked at.
    pub fn stretches(&self) -> Vec<(u64, u64)> {
        let all = self.structures.iter();
        all.map(|one| (one.at, one.len)).collect()
    }

    /// Tells of the first read and the first write of each field.
    pub fn touched(&mut self, touch: &Touch) {
        let found =
            (self.structures.iter()).find(|one| (one.at..one.at + one.len).contains(&touch.at));
        let Some(one) = found else {
            return;
        };
        let inside = touch.at - one.at;
        let field = one.fields.range(..=inside).next_back();
        let (begins, name) = field.map_or((0, "?"), |(at, name)| (*at, name));
        if !self.told.insert((one.at + begins, touch.write)) {
            return;
        }
        let before = self.names.partition_point(|(at, _)| *at <= touch.from);
        let from = match before.checked_sub(1).and_then(|at| self.names.get(at)) {
            Some((at, name)) => format!("{name}+{:#x}", touch.from - at),
            None => format!("{:#x}", touch.from),
        };
        let did = if touch.write { "writes" } else { "reads" };
        println!(
            "{from} {did} {} +{inside:#x} {name}, which had {:#x}",
            one.asked, touch.had
        );
    }
}
