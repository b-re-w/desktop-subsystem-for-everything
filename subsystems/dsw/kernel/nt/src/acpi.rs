//! What the computer has, in the tables an NT kernel looks for (ACPI): one processor with its own
//! interrupt controller, and none of the devices of old. The tables are only data. No device is behind
//! them, and none is needed: what the guest uses of the host's, its drivers ask the host for.
//!
//! Their form is the public specification's.

use crate::space::{Holds, Space, KERNEL};
use crate::Result;
use dsx_memory::PAGE;

/// Who made them, as the tables say it: six bytes and eight.
const MAKER: &[u8; 6] = b"DSX   ";
const TABLE: &[u8; 8] = b"DSW     ";

/// The length of what every table begins with.
const HEADER: usize = 36;
/// The length of the table of fixed facts in the form of version 6.
const FACTS: usize = 276;

/// Of the flags of the table of fixed facts: `wbinvd` works, there are no buttons, and there is none of
/// the hardware that the specification once asked for.
const FLAGS: u32 = 1 | 1 << 4 | 1 << 5 | 1 << 20;
/// Of its flags for the start of old computers: there is no screen and no clock of theirs, and nobody may
/// look for either.
const NONE_OF_OLD: u16 = 1 << 2 | 1 << 5;

/// The bytes add up to 0 with this one.
fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, byte| sum.wrapping_sub(*byte))
}

fn table(name: &[u8; 4], version: u8, body: &[u8]) -> Vec<u8> {
    let mut table = name.to_vec();
    table.extend(((HEADER + body.len()) as u32).to_le_bytes());
    table.extend([version, 0]);
    table.extend(MAKER);
    table.extend(TABLE);
    table.extend(1u32.to_le_bytes());
    table.extend(b"DSX ");
    table.extend(1u32.to_le_bytes());
    table.extend(body);
    table[9] = sum(&table);
    table
}

/// The table of fixed facts, for the description of devices at `devices`.
fn facts(devices: u64) -> Vec<u8> {
    let mut body = vec![0; FACTS - HEADER];
    let mut put =
        |at: usize, bytes: &[u8]| body[at - HEADER..][..bytes.len()].copy_from_slice(bytes);
    // Neither in the old form's 32 bits: this one is the newer form's.
    put(109, &NONE_OF_OLD.to_le_bytes());
    put(112, &FLAGS.to_le_bytes());
    // Version 6.3, of which the second number is here.
    put(131, &[3]);
    put(140, &devices.to_le_bytes());
    table(b"FACP", 6, &body)
}

/// The table of interrupt controllers: that of each of `processors`.
fn controllers(processors: u8) -> Vec<u8> {
    let mut body = (dsx_syscall::bare::LOCAL_APIC as u32)
        .to_le_bytes()
        .to_vec();
    // None of the controllers of old.
    body.extend(0u32.to_le_bytes());
    for number in 0..processors {
        body.extend([0, 8, number, number]);
        body.extend(1u32.to_le_bytes());
    }
    table(b"APIC", 5, &body)
}

/// Where the tables are, for whoever is to look for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tables {
    /// The first of them, by its place in memory and by the kernel's address of it.
    pub at: u64,
    pub address: u64,
    pub len: u32,
}

/// Puts the tables for `processors` into `space`.
pub fn put(space: &mut Space<'_>, processors: u8) -> Result<Tables> {
    // One page has all of them. They name each other by their places in memory.
    let at = space.take(PAGE, PAGE, Holds::Data)?;
    let mut bytes = Vec::new();
    let mut add = |table: Vec<u8>| {
        let place = at + bytes.len() as u64;
        bytes.extend(table);
        bytes.resize(bytes.len().next_multiple_of(16), 0);
        place
    };
    // First, the one that leads to the rest: its place is known before they are.
    const ROOT: usize = 36;
    add(vec![0; ROOT]);
    let devices = add(table(b"DSDT", 2, &[]));
    let listed = [add(facts(devices)), add(controllers(processors))];
    let all = add(table(b"XSDT", 1, &listed.map(u64::to_le_bytes).concat()));

    let mut root = b"RSD PTR ".to_vec();
    root.push(0);
    root.extend(MAKER);
    root.push(2);
    root.extend(0u32.to_le_bytes());
    root.extend((ROOT as u32).to_le_bytes());
    root.extend(all.to_le_bytes());
    root.extend([0; 4]);
    root[8] = sum(&root[..20]);
    root[32] = sum(&root);
    bytes[..ROOT].copy_from_slice(&root);
    space.put(at, &bytes)?;
    space.map(KERNEL + at, at, PAGE, dsx_memory::Access::READ_WRITE)?;
    Ok(Tables {
        at,
        address: KERNEL + at,
        len: ROOT as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{place, u64_at};
    use dsx_memory::Pool;

    #[test]
    fn w_fr1_the_tables_say_what_the_computer_has_and_that_it_has_nothing_of_old() {
        let memory = Pool::create(16 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let tables = put(&mut space, 2).unwrap();
        let read = |at: u64, len: usize| {
            let mut bytes = vec![0; len];
            memory.read(at, &mut bytes).unwrap();
            bytes
        };
        let table = |at: u64| {
            let len = place(&read(at, 8), 4).unwrap();
            let bytes = read(at, len);
            assert_eq!(sum(&bytes), 0, "{:?}", &bytes[..4]);
            bytes
        };
        let root = read(tables.at, 36);
        assert_eq!(
            (&root[..8], sum(&root[..20]), sum(&root)),
            (&b"RSD PTR "[..], 0, 0)
        );
        let all = table(u64_at(&root, 24).unwrap());
        assert_eq!((&all[..4], all.len()), (&b"XSDT"[..], HEADER + 16));
        let facts = table(u64_at(&all, HEADER).unwrap());
        assert_eq!((&facts[..4], facts.len()), (&b"FACP"[..], FACTS));
        assert_eq!(place(&facts, 112).unwrap() as u32, FLAGS);
        assert_eq!(&table(u64_at(&facts, 140).unwrap())[..4], b"DSDT");
        let controllers = table(u64_at(&all, HEADER + 8).unwrap());
        assert_eq!(&controllers[..4], b"APIC");
        assert_eq!(controllers.len(), HEADER + 8 + 2 * 8);
    }
}
