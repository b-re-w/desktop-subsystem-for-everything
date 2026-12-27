//! The guest's memory as the start fills it, and the tables that lead the kernel's addresses to it.
//!
//! The kernel gets its memory as one piece, and takes over what is told of here: which pages hold
//! something, and what. Everything the start puts there is taken from the memory's beginning on, one
//! after the other, and is at [`KERNEL`] and its own place. No page is touched but those.

use crate::Result;
use dsx_memory::{Access, Pool, PAGE};
use dsx_syscall::x86_64::{leads_to, page_entry, table_entry};

/// Where the kernel's addresses for the start begin: address `KERNEL + at` is the byte `at` of memory.
pub const KERNEL: u64 = 0xFFFF_F800_0000_0000;
/// The page of the system's that every program reads, by the address that is a part of its interface.
pub const SHARED_WITH_PROGRAMS: u64 = 0xFFFF_F780_0000_0000;
/// The last 4 MiB of addresses, which the kernel maps its processor's own things in.
const LAST: u64 = 0xFFFF_FFFF_FFC0_0000;
/// Which entry of the top table leads to that table itself, so that the kernel finds its tables at
/// addresses.
const ITSELF: u64 = 0x1ED;

/// The lowest byte that is used. A processor that is started later needs pages below, and nothing is at
/// address 0.
const FIRST: u64 = 1 << 20;
/// The stretch of the kernel's image: it may be led to by large pages.
const LARGE: u64 = 2 << 20;

const USER: u64 = 1 << 2;

/// What a stretch of memory holds, as the kernel's own names for it end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// The kernel and the libraries it names.
    SystemCode,
    /// What is only for the start.
    Heap,
    /// The page tables, and what else the kernel goes on using.
    Data,
    Stack,
    /// What the kernel keeps of its first processor.
    Processor,
    Settings,
    Letters,
    /// What the firmware goes on using.
    Firmware,
    /// Nothing.
    Free,
}

impl Holds {
    /// Its name among the kernel's own.
    pub fn name(self) -> &'static str {
        match self {
            Holds::SystemCode => "LoaderSystemCode",
            Holds::Heap => "LoaderOsloaderHeap",
            Holds::Data => "LoaderMemoryData",
            Holds::Stack => "LoaderStartupKernelStack",
            Holds::Processor => "LoaderStartupPcrPage",
            Holds::Settings => "LoaderRegistryData",
            Holds::Letters => "LoaderNlsData",
            Holds::Firmware => "LoaderFirmwarePermanent",
            Holds::Free => "LoaderFree",
        }
    }

    pub const ALL: [Holds; 9] = [
        Holds::SystemCode,
        Holds::Heap,
        Holds::Data,
        Holds::Stack,
        Holds::Processor,
        Holds::Settings,
        Holds::Letters,
        Holds::Firmware,
        Holds::Free,
    ];
}

/// A stretch of memory, whole pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    pub at: u64,
    pub len: u64,
    pub holds: Holds,
}

pub struct Space<'a> {
    memory: &'a Pool,
    /// The first byte that nothing took yet.
    next: u64,
    taken: Vec<Stretch>,
    top: u64,
}

impl<'a> Space<'a> {
    /// `memory` is new: all of it is zeros, and nothing of it is used.
    pub fn new(memory: &'a Pool) -> Result<Space<'a>> {
        let mut space = Space {
            memory,
            next: FIRST,
            taken: Vec::new(),
            top: 0,
        };
        space.top = space.take(PAGE, PAGE, Holds::Data)?;
        space.set(space.top + ITSELF * 8, entry(table_entry(space.top)))?;
        // The tables are there, with nothing in them. The kernel fills them.
        space.table_for(LAST)?;
        Ok(space)
    }

    /// The table that a processor begins with.
    pub fn top(&self) -> u64 {
        self.top
    }

    pub fn memory(&self) -> &'a Pool {
        self.memory
    }

    /// Has the kernel read the first page of memory at address 0. The start of every PC has it so, with what
    /// the firmware of old kept there, and the kernel copies it whichever firmware there is. It is empty, and
    /// nobody can write there.
    pub fn lowest(&mut self) -> Result<()> {
        let first = Stretch {
            at: 0,
            len: PAGE,
            holds: Holds::Firmware,
        };
        self.taken.insert(0, first);
        self.map(0, 0, PAGE, Access::READ)
    }

    /// Takes `len` bytes for what `holds` says, whole pages from a multiple of `grain` on.
    pub fn take(&mut self, len: u64, grain: u64, holds: Holds) -> Result<u64> {
        let at = self.next.next_multiple_of(grain.max(PAGE));
        let len = len.max(1).next_multiple_of(PAGE);
        let end = at.checked_add(len).filter(|end| *end <= self.memory.len());
        self.next = end.ok_or_else(|| {
            format!(
                "the guest's memory of {} MiB has no room for what the kernel starts with",
                self.memory.len() >> 20
            )
        })?;
        self.taken.push(Stretch { at, len, holds });
        Ok(at)
    }

    /// Takes room for `bytes`, puts them there and has the kernel reach them. Their address.
    pub fn give(&mut self, bytes: &[u8], holds: Holds) -> Result<u64> {
        let at = self.take(bytes.len() as u64, PAGE, holds)?;
        self.put(at, bytes)?;
        self.map(KERNEL + at, at, bytes.len() as u64, Access::READ_WRITE)?;
        Ok(KERNEL + at)
    }

    /// Takes `len` bytes for a stack and has the kernel reach them. Where they begin in memory.
    ///
    /// The page below belongs to it as well: what was right below the first thread's stack was gone when the
    /// kernel came to read it. A kernel's stacks end at a page that is not there, so that what goes over the
    /// end is found, and it seems to make that page of whatever is there.
    pub fn take_stack(&mut self, len: u64) -> Result<u64> {
        let whole = PAGE + len;
        let at = self.take(whole, PAGE, Holds::Stack)?;
        self.map(KERNEL + at, at, whole, Access::READ_WRITE)?;
        Ok(at + PAGE)
    }

    /// Room for an image of the kernel's, `len` bytes, with `behind` bytes of addresses after it that lead
    /// nowhere and that nothing else gets.
    pub fn take_image(&mut self, len: u64, behind: u64) -> Result<u64> {
        let at = self.take(len, LARGE, Holds::SystemCode)?;
        self.next = self.next.saturating_add(behind).next_multiple_of(PAGE);
        Ok(at)
    }

    /// Writes `bytes` at `at` of memory. Pages of zeros are not touched: they are zeros already.
    pub fn put(&mut self, at: u64, bytes: &[u8]) -> Result<()> {
        let mut done = 0;
        while done < bytes.len() {
            let now = at + done as u64;
            let len = (PAGE - now % PAGE).min((bytes.len() - done) as u64) as usize;
            let part = &bytes[done..done + len];
            if part.iter().any(|byte| *byte != 0) {
                let put = self
                    .memory
                    .commit(now, len as u64)
                    .and_then(|()| self.memory.write(now, part));
                put.map_err(|why| format!("the host gave no memory for the guest: {why}"))?;
            }
            done += len;
        }
        Ok(())
    }

    fn set(&mut self, at: u64, word: u64) -> Result<()> {
        self.put(at, &word.to_le_bytes())
    }

    /// Changes `len` bytes at `at`, which were put there before, to `bytes`, also where those are zeros.
    pub fn change(&mut self, at: u64, bytes: &[u8]) -> Result<()> {
        let changed = (self.memory)
            .commit(at, bytes.len() as u64)
            .and_then(|()| self.memory.write(at, bytes));
        changed.map_err(|why| format!("the host gave no memory for the guest: {why}"))
    }

    fn word(&self, at: u64) -> Result<u64> {
        word_in(self.memory, at)
    }

    /// The last table for `address`, which is made with those above it when it is not there.
    fn table_for(&mut self, address: u64) -> Result<u64> {
        let mut table = self.top;
        for shift in [39, 30, 21] {
            let at = table + (address >> shift & 511) * 8;
            let mut held = self.word(at)?;
            if held == 0 {
                held = entry(table_entry(self.take(PAGE, PAGE, Holds::Data)?));
                self.set(at, held)?;
            }
            table = leads_to(held);
        }
        Ok(table)
    }

    /// Leads the kernel's `len` bytes from `address` to those from `at`, for the kernel alone.
    pub fn map(&mut self, address: u64, at: u64, len: u64, access: Access) -> Result<()> {
        self.lead(address, at, len, |page| entry(page_entry(page, access)))
    }

    /// As [`Space::map`], for a program's code too: what a kernel does for its first program. The start
    /// itself has none.
    pub fn map_for_programs(
        &mut self,
        address: u64,
        at: u64,
        len: u64,
        access: Access,
    ) -> Result<()> {
        self.lead(address, at, len, |page| page_entry(page, access))?;
        // Each table on the way has to say so as well.
        for page in 0..len.div_ceil(PAGE) {
            let mut table = self.top;
            for shift in [39, 30, 21] {
                let place = table + ((address + page * PAGE) >> shift & 511) * 8;
                let held = self.word(place)? | USER;
                self.set(place, held)?;
                table = leads_to(held);
            }
        }
        Ok(())
    }

    fn lead(&mut self, address: u64, at: u64, len: u64, entry: impl Fn(u64) -> u64) -> Result<()> {
        for page in 0..len.div_ceil(PAGE) {
            let address = address + page * PAGE;
            let table = self.table_for(address)?;
            self.set(table + (address >> 12 & 511) * 8, entry(at + page * PAGE))?;
        }
        Ok(())
    }

    /// Where `address` leads, as a processor finds it. `None` where nothing is.
    pub fn find(&self, address: u64) -> Result<Option<u64>> {
        found(self.memory, self.top, address)
    }

    /// What was taken, each by itself.
    pub fn taken(&self) -> &[Stretch] {
        &self.taken
    }

    /// Everything there is of memory, in order, with nothing left out and nothing twice.
    pub fn stretches(&self) -> Vec<Stretch> {
        let mut all: Vec<Stretch> = Vec::new();
        let mut add = |at: u64, end: u64, holds: Holds| {
            if at == end {
                return;
            }
            match all.last_mut() {
                Some(last) if last.holds == holds => last.len += end - at,
                _ => all.push(Stretch {
                    at,
                    len: end - at,
                    holds,
                }),
            }
        };
        let mut at = 0;
        for stretch in &self.taken {
            add(at, stretch.at, Holds::Free);
            at = stretch.at + stretch.len;
            add(stretch.at, at, stretch.holds);
        }
        add(at, self.memory.len() / PAGE * PAGE, Holds::Free);
        all
    }
}

fn word_in(memory: &Pool, at: u64) -> Result<u64> {
    let mut word = [0; 8];
    let read = memory
        .commit(at, 8)
        .and_then(|()| memory.read(at, &mut word));
    read.map_err(|why| format!("the guest's memory cannot be read: {why}"))?;
    Ok(u64::from_le_bytes(word))
}

/// Where `address` leads in `memory` by the tables whose first is at `top`.
fn found(memory: &Pool, top: u64, address: u64) -> Result<Option<u64>> {
    walk(memory, top, address, &mut |_| {})
}

/// The pages of the tables that a processor with those at `top` reads for `address`.
pub fn tables_to(memory: &Pool, top: u64, address: u64) -> Vec<u64> {
    let mut tables = Vec::new();
    // One that leads nowhere has some all the same.
    let _ = walk(memory, top, address, &mut |table| tables.push(table));
    tables
}

/// As [`found`]. `reads` is told of each table on the way.
fn walk(memory: &Pool, top: u64, address: u64, reads: &mut dyn FnMut(u64)) -> Result<Option<u64>> {
    const IS_LARGE: u64 = 1 << 7;
    let mut table = leads_to(top);
    for shift in [39, 30, 21, 12] {
        reads(table);
        let held = word_in(memory, table + (address >> shift & 511) * 8)?;
        if held & 1 == 0 {
            return Ok(None);
        }
        table = leads_to(held);
        // One entry for all that is below it.
        if matches!(shift, 30 | 21) && held & IS_LARGE != 0 {
            let inside = (1 << shift) - 1;
            return Ok(Some(table & !inside | address & inside));
        }
    }
    Ok(Some(table + address % PAGE))
}

/// The place in memory that `address` leads to, as a processor with the tables at `top` finds it. `None` where
/// nothing is.
pub fn leads_from(memory: &Pool, top: u64, address: u64) -> Option<u64> {
    found(memory, top, address).ok()?
}

/// The word at `address`, as a processor with the tables at `top` reads it. `None` where nothing is.
pub fn read(memory: &Pool, top: u64, address: u64) -> Option<u64> {
    let at = found(memory, top, address).ok()??;
    word_in(memory, at).ok()
}

/// Fills `into` with what is at `address`, as [`read`] finds it. `None` where nothing is.
pub fn read_all(memory: &Pool, top: u64, address: u64, into: &mut [u8]) -> Option<()> {
    let mut done = 0;
    while done < into.len() {
        let now = address.checked_add(done as u64)?;
        let len = (PAGE - now % PAGE).min((into.len() - done) as u64) as usize;
        let at = found(memory, top, now).ok()??;
        memory.commit(at, len as u64).ok()?;
        memory.read(at, &mut into[done..done + len]).ok()?;
        done += len;
    }
    Some(())
}

/// Writes `bytes` at `address`, as [`read`] finds it. `None`, and nothing or a part written, where nothing is.
pub fn write(memory: &Pool, top: u64, address: u64, bytes: &[u8]) -> Option<()> {
    let mut done = 0;
    while done < bytes.len() {
        let now = address.checked_add(done as u64)?;
        let len = (PAGE - now % PAGE).min((bytes.len() - done) as u64) as usize;
        let at = found(memory, top, now).ok()??;
        memory.commit(at, len as u64).ok()?;
        memory.write(at, &bytes[done..done + len]).ok()?;
        done += len;
    }
    Some(())
}

/// An entry of a table that is the kernel's alone.
fn entry(for_programs: u64) -> u64 {
    for_programs & !USER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr9_the_start_touches_only_the_pages_it_fills_and_says_what_all_of_them_hold() {
        let memory = Pool::create(64 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let image = space.take_image(3 * PAGE + 1, 2 * PAGE).unwrap();
        assert_eq!(image % LARGE, 0);
        space.lowest().unwrap();
        assert_eq!(space.find(8), Ok(Some(8)));
        let settings = space.give(&[7; 5000], Holds::Settings).unwrap();
        assert_eq!(
            space.find(settings + 4999),
            Ok(Some(settings - KERNEL + 4999))
        );
        assert_eq!(space.find(settings + 2 * PAGE), Ok(None));
        // Nothing is right behind the image.
        assert!(settings - KERNEL >= image + 6 * PAGE);
        assert_eq!(space.find(KERNEL + image + 4 * PAGE), Ok(None));
        let mut read = [0; 2];
        memory.read(settings - KERNEL + 4999, &mut read).unwrap();
        assert_eq!(read, [7, 0]);

        let all = space.stretches();
        let mut at = 0;
        for stretch in &all {
            assert_eq!(stretch.at, at);
            at += stretch.len;
        }
        assert_eq!(at, memory.len());
        let of = |holds| all.iter().filter(move |one| one.holds == holds);
        assert_eq!(
            of(Holds::Settings).map(|one| one.len).sum::<u64>(),
            2 * PAGE
        );
        assert_eq!(of(Holds::SystemCode).next().unwrap().at, image);
        assert!(space.take(64 << 20, PAGE, Holds::Data).is_err());
    }

    #[test]
    fn w_fr1_a_programs_page_is_reached_through_tables_that_say_so_and_the_kernels_is_not() {
        let memory = Pool::create(16 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let at = space.take(PAGE, PAGE, Holds::Data).unwrap();
        let program = 0x40_0000;
        space
            .map(KERNEL + at, at, PAGE, Access::READ_WRITE)
            .unwrap();
        space
            .map_for_programs(program, at, PAGE, Access::READ_EXECUTE)
            .unwrap();
        let is_for_programs = |address: u64| {
            let mut table = space.top();
            [39, 30, 21, 12].into_iter().all(|shift| {
                let held = space.word(table + (address >> shift & 511) * 8).unwrap();
                table = leads_to(held);
                held & USER != 0
            })
        };
        assert!(is_for_programs(program) && !is_for_programs(KERNEL + at));
        assert_eq!(space.find(program), space.find(KERNEL + at));
        // The top table is among what it leads to.
        let itself = 0xFFFF << 48 | ITSELF << 39 | ITSELF << 30 | ITSELF << 21 | ITSELF << 12;
        assert_eq!(space.find(itself), Ok(Some(space.top())));
    }
}
