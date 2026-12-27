//! What the loader hands the kernel: one structure with lists of the memory, of the libraries, and of
//! where the settings and the tables of letters are. Where each field is, the kernel's own symbols say.

use crate::acpi::Tables;
use crate::linked::Linked;
use crate::space::{Holds, Space, KERNEL};
use crate::symbols::{Layout, Symbols};
use crate::Result;
use dsx_memory::PAGE;

/// How long the first stack is.
const STACK: u64 = 6 * PAGE;

/// The tables of letters: of the two old sets of them, and of small and large ones.
#[derive(Debug, Clone, Default)]
pub struct Letters {
    pub ansi: Vec<u8>,
    pub oem: Vec<u8>,
    pub cases: Vec<u8>,
}

/// What the kernel is handed beside itself.
pub struct Given<'a> {
    pub linked: &'a Linked,
    /// The hive `SYSTEM`, whole.
    pub settings: &'a [u8],
    pub letters: &'a Letters,
    pub tables: Tables,
    /// The words of its command line.
    pub options: &'a str,
}

/// What the kernel begins with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handed {
    /// The kernel's address of the structure.
    pub block: u64,
    /// Where its first stack ends.
    pub stack: u64,
}

/// A structure that is being filled in.
struct Filled<'a> {
    layout: &'a Layout,
    bytes: Vec<u8>,
}

impl<'a> Filled<'a> {
    fn new(layout: &'a Layout) -> Self {
        Self {
            layout,
            bytes: vec![0; layout.len],
        }
    }

    fn put(&mut self, field: &str, bytes: &[u8]) -> Result<()> {
        let at = self.layout.field(field)?;
        let into = self.bytes.get_mut(at..at.saturating_add(bytes.len()));
        let into = into.ok_or_else(|| format!("{field} lies outside {}", self.layout.name))?;
        into.copy_from_slice(bytes);
        Ok(())
    }

    fn word(&mut self, field: &str, word: u64) -> Result<()> {
        self.put(field, &word.to_le_bytes())
    }

    fn number(&mut self, field: &str, number: u32) -> Result<()> {
        self.put(field, &number.to_le_bytes())
    }

    /// A text as the system has them: its length twice, and where it is.
    fn text(&mut self, field: &str, (len, at): (usize, u64)) -> Result<()> {
        let len = u16::try_from(len).map_err(|_| format!("{field} is too long"))?;
        let mut bytes = [len.to_le_bytes(), len.to_le_bytes()].concat();
        bytes.extend([0; 4]);
        bytes.extend(at.to_le_bytes());
        self.put(field, &bytes)
    }
}

/// A list of the system's, which goes round: each part names the next one and the one before.
fn linked(space: &mut Space<'_>, head: u64, parts: &[u64]) -> Result<()> {
    let mut ring = vec![head];
    ring.extend(parts);
    for (index, part) in ring.iter().enumerate() {
        let next = ring[(index + 1) % ring.len()];
        let before = ring[(index + ring.len() - 1) % ring.len()];
        let words = [next, before].map(u64::to_le_bytes).concat();
        space.change(part - KERNEL, &words)?;
    }
    Ok(())
}

/// Puts everything into `space`, laid out as `symbols` say.
pub fn hand(space: &mut Space<'_>, symbols: &Symbols, given: &Given<'_>) -> Result<Handed> {
    let layout = symbols.layout("_LOADER_PARAMETER_BLOCK")?;
    let more = symbols.layout("_LOADER_PARAMETER_EXTENSION")?;
    let stack = space.take(STACK, PAGE, Holds::Stack)?;
    space.map(KERNEL + stack, stack, STACK, dsx_memory::Access::READ_WRITE)?;
    let stack = KERNEL + stack + STACK;

    // First a place for each, so that they can name each other.
    let block_at = space.give(&vec![0; layout.len], Holds::Heap)?;
    let more_at = space.give(&vec![0; more.len], Holds::Heap)?;

    let mut extension = Filled::new(&more);
    extension.number("Size", more.len as u32)?;
    extension.word("AcpiTable", given.tables.address)?;
    extension.number("AcpiTableSize", given.tables.len)?;

    let mut block = Filled::new(&layout);
    block.number("OsMajorVersion", 10)?;
    block.number("OsMinorVersion", 0)?;
    block.number("Size", layout.len as u32)?;
    block.word("KernelStack", stack)?;
    block.number("RegistryLength", given.settings.len() as u32)?;
    let settings = space.give(given.settings, Holds::Settings)?;
    block.word("RegistryBase", settings)?;
    // The disk and the folder the system is on, by the names it had before any driver.
    for (field, text) in [
        ("ArcBootDeviceName", "multi(0)disk(0)rdisk(0)partition(1)"),
        ("ArcHalDeviceName", "multi(0)disk(0)rdisk(0)partition(1)"),
        ("NtBootPathName", r"\Windows\"),
        ("NtHalPathName", r"\"),
        ("LoadOptions", given.options),
    ] {
        let text = [text.as_bytes(), &[0]].concat();
        block.word(field, space.give(&text, Holds::Heap)?)?;
    }
    let letters = symbols.layout("_NLS_DATA_BLOCK")?;
    let mut filled = Filled::new(&letters);
    for (field, table) in [
        ("AnsiCodePageData", &given.letters.ansi),
        ("OemCodePageData", &given.letters.oem),
        ("UnicodeCaseTableData", &given.letters.cases),
    ] {
        filled.word(field, space.give(table, Holds::Letters)?)?;
    }
    block.word("NlsData", space.give(&filled.bytes, Holds::Heap)?)?;
    // No disk is told of by the firmware: there is none. The list of them is there and empty.
    let disks = space.give(&[0; 16], Holds::Heap)?;
    linked(space, disks, &[])?;
    block.word("ArcDiskInformation", disks)?;
    block.word("Extension", more_at)?;

    space.change(block_at - KERNEL, &block.bytes)?;
    space.change(more_at - KERNEL, &extension.bytes)?;
    // Every list has its head there, and one with nothing in it names itself.
    for (at, layout) in [(block_at, &layout), (more_at, &more)] {
        for (_, field) in (layout.fields.iter()).filter(|(name, _)| name.ends_with("ListHead")) {
            linked(space, at + *field as u64, &[])?;
        }
    }
    let libraries = libraries(space, symbols, given.linked)?;
    let head = layout.field("LoadOrderListHead")? as u64;
    linked(space, block_at + head, &libraries)?;
    // Last: what was taken until here is in it.
    let memory = memory(space, symbols)?;
    let head = layout.field("MemoryDescriptorListHead")? as u64;
    linked(space, block_at + head, &memory)?;
    Ok(Handed {
        block: block_at,
        stack,
    })
}

/// The entries of the libraries, each at the place its part of the list is.
fn libraries(space: &mut Space<'_>, symbols: &Symbols, linked: &Linked) -> Result<Vec<u64>> {
    let layout = symbols.layout("_KLDR_DATA_TABLE_ENTRY")?;
    let link = layout.field("InLoadOrderLinks")? as u64;
    let mut parts = Vec::new();
    for library in &linked.libraries {
        let wide = |text: &str| -> Vec<u8> {
            let units = text.encode_utf16().chain([0]);
            units.flat_map(u16::to_le_bytes).collect()
        };
        let folder = r"\SystemRoot\system32\";
        let path = wide(&format!("{folder}{}", library.name));
        let at = space.give(&path, Holds::Heap)?;
        let mut entry = Filled::new(&layout);
        entry.word("DllBase", library.base)?;
        entry.word("EntryPoint", library.entry)?;
        entry.number("SizeOfImage", library.len)?;
        // Without the zero at its end.
        let before = folder.len() * 2;
        entry.text("FullDllName", (path.len() - 2, at))?;
        let name = (path.len() - 2 - before, at + before as u64);
        entry.text("BaseDllName", name)?;
        entry.put("LoadCount", &1u16.to_le_bytes())?;
        parts.push(space.give(&entry.bytes, Holds::Heap)? + link);
    }
    Ok(parts)
}

/// The entries of the stretches of memory.
fn memory(space: &mut Space<'_>, symbols: &Symbols) -> Result<Vec<u64>> {
    let layout = symbols.layout("_MEMORY_ALLOCATION_DESCRIPTOR")?;
    let link = layout.field("ListEntry")? as u64;
    let numbers = symbols.numbers("_TYPE_OF_MEMORY")?;
    let kinds: Vec<(Holds, u32)> = (Holds::ALL.into_iter())
        .map(|holds| Ok((holds, numbers.field(holds.name())? as u32)))
        .collect::<Result<_>>()?;
    let len = (layout.len as u64).next_multiple_of(16);
    // The entries are a stretch as well, and so may be a table that leads to them, so there is room for
    // more than there are now.
    let most = space.stretches().len() as u64 + 8;
    let room = space.give(&vec![0; (most * len) as usize], Holds::Heap)?;
    let all = space.stretches();
    if all.len() as u64 > most {
        return Err("the guest's memory is in too many stretches".to_owned());
    }
    let mut parts = Vec::new();
    for (index, stretch) in (0..).zip(&all) {
        let mut entry = Filled::new(&layout);
        let kind = kinds.iter().find(|(holds, _)| *holds == stretch.holds);
        entry.number("MemoryType", kind.map_or(0, |(_, number)| *number))?;
        entry.word("BasePage", stretch.at / PAGE)?;
        entry.word("PageCount", stretch.len / PAGE)?;
        let at = room + index * len;
        space.change(at - KERNEL, &entry.bytes)?;
        parts.push(at + link);
    }
    Ok(parts)
}
