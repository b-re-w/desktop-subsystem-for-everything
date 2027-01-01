//! The firmware that the kernel finds (UEFI): the services that stay after the start, as a table of
//! functions, and the map of memory. Their form is the public specification's; where a field of the
//! kernel's own is, its symbols say.
//!
//! The functions are a few instructions of ours in the guest's memory. The time and the end of the computer
//! are asked of the host, by a port each. There is no store of the firmware's variables: none is found, and
//! none is taken. Of everything else the answer is the specification's own for a service that there is not.

use crate::space::{Holds, Space, KERNEL};
use crate::symbols::Symbols;
use crate::Result;
use dsx_memory::{Access, PAGE};

/// What a function answers. Those that say what is wrong have the highest bit.
const WRONG: u64 = 1 << 63;
const UNSUPPORTED: u64 = WRONG | 3;
const DEVICE_ERROR: u64 = WRONG | 7;
const NOT_FOUND: u64 = WRONG | 14;

/// The ports by which the functions ask the host, which no device ever had.
pub const TIME: u16 = 0xE4;
pub const END: u16 = 0xE5;

/// The specification's version 2.7, as it writes one.
const VERSION: u32 = 2 << 16 | 70;

/// How long an entry of the map is said to be: as firmwares do, longer than what is in it, so that nobody
/// takes the length for granted.
const ENTRY: usize = 48;

// What a stretch of the map holds.
const LOADERS: u32 = 2;
const SERVICES_CODE: u32 = 5;
const SERVICES_DATA: u32 = 6;
const TABLES: u32 = 9;
/// It is ordinary memory, and the services use it for as long as the computer runs.
const ORDINARY: u64 = 1 << 3;
const STAYS: u64 = 1 << 63;

/// `mov rax, answer`, `ret`.
fn answers(answer: u64) -> Vec<u8> {
    let mut code = vec![0x48, 0xB8];
    code.extend(answer.to_le_bytes());
    code.push(0xC3);
    code
}

/// Asks the host by `port`, which reads the function's arguments itself and says 0 when it did it:
/// `in eax, port`, `test eax, eax`, `jz` to the `ret` of what follows.
fn asks(port: u16) -> Vec<u8> {
    let wrong = answers(DEVICE_ERROR);
    let mut code = vec![0xE5, port as u8, 0x85, 0xC0, 0x74, wrong.len() as u8 - 1];
    code.extend(wrong);
    code
}

/// Puts the firmware into `space`. `tables` is the page with the tables of what the computer has. What the
/// kernel is handed of it, and where in that its list of resources is, which is empty and still to be closed;
/// or `None` for a kernel whose symbols know of no such firmware.
pub fn put(
    space: &mut Space<'_>,
    symbols: &Symbols,
    tables: u64,
) -> Result<Option<(Vec<u8>, usize)>> {
    let Ok(whole) = symbols.layout("_FIRMWARE_INFORMATION_LOADER_BLOCK") else {
        return Ok(None);
    };
    let own = symbols.layout("_EFI_FIRMWARE_INFORMATION")?;
    let services = symbols.layout("_VIRTUAL_EFI_RUNTIME_SERVICES")?;

    let mut code = Vec::new();
    let mut add = |part: Vec<u8>| {
        let at = code.len() as u64;
        code.extend(part);
        code.resize(code.len().next_multiple_of(16), 0xCC);
        at
    };
    let absent = add(answers(UNSUPPORTED));
    let none = add(answers(NOT_FOUND));
    let (time, end) = (add(asks(TIME)), add(asks(END)));
    let code_at = space.take(code.len() as u64, PAGE, Holds::Firmware)?;
    space.put(code_at, &code)?;
    space.map(KERNEL + code_at, code_at, PAGE, Access::READ_EXECUTE)?;

    let mut table = vec![0; services.len];
    for (name, at) in &services.fields {
        let function = match name.as_str() {
            "GetTime" => time,
            "ResetSystem" => end,
            "GetVariable" | "GetNextVariableName" => none,
            _ => absent,
        };
        let word = (KERNEL + code_at + function).to_le_bytes();
        let into = table.get_mut(*at..at + 8);
        into.ok_or("the firmware's table is shorter than its fields")?
            .copy_from_slice(&word);
    }
    // The map is behind the table, in the same page.
    let map_at = table.len().next_multiple_of(16);
    let data_at = space.take(PAGE, PAGE, Holds::Firmware)?;
    let len = space.memory().len() / PAGE * PAGE;
    let after = data_at + PAGE;
    let mut map = Vec::new();
    for (kind, from, to, rights) in [
        // What the loader left there is told of in the loader's own list.
        (LOADERS, 0, tables, ORDINARY),
        (TABLES, tables, tables + PAGE, ORDINARY),
        (LOADERS, tables + PAGE, code_at, ORDINARY),
        (SERVICES_CODE, code_at, code_at + PAGE, ORDINARY | STAYS),
        (LOADERS, code_at + PAGE, data_at, ORDINARY),
        (SERVICES_DATA, data_at, after, ORDINARY | STAYS),
        (LOADERS, after, len, ORDINARY),
    ] {
        if from == to {
            continue;
        }
        let address = if rights & STAYS != 0 {
            KERNEL + from
        } else {
            0
        };
        let mut entry = u64::from(kind).to_le_bytes().to_vec();
        for word in [from, address, (to - from) / PAGE, rights] {
            entry.extend(word.to_le_bytes());
        }
        entry.resize(ENTRY, 0);
        map.extend(entry);
    }
    let map_len = map.len() as u32;
    table.resize(map_at, 0);
    table.extend(map);
    space.put(data_at, &table)?;
    space.map(KERNEL + data_at, data_at, PAGE, Access::READ_WRITE)?;

    let mut handed = vec![0; whole.len];
    let own_at = whole.field("u")?;
    let mut put = |at: usize, bytes: &[u8]| -> Result<()> {
        let into = handed.get_mut(at..at + bytes.len());
        into.ok_or("what the kernel is told of its firmware does not fit")?
            .copy_from_slice(bytes);
        Ok(())
    };
    // The first bit says that the firmware is of this kind.
    put(whole.field("FirmwareTypeUefi")?, &[1])?;
    let field = |name: &str| own.field(name).map(|at| own_at + at);
    put(field("FirmwareVersion")?, &VERSION.to_le_bytes())?;
    let services = KERNEL + data_at;
    put(field("VirtualEfiRuntimeServices")?, &services.to_le_bytes())?;
    let map = services + map_at as u64;
    put(field("EfiMemoryMap")?, &map.to_le_bytes())?;
    put(field("EfiMemoryMapSize")?, &map_len.to_le_bytes())?;
    let entry = (ENTRY as u32).to_le_bytes();
    put(field("EfiMemoryMapDescriptorSize")?, &entry)?;
    Ok(Some((handed, field("FirmwareResourceList")?)))
}

/// The time `since` the year 1970 as the firmware gives it, in the time zone of Greenwich.
pub fn time(since: std::time::Duration) -> [u8; 16] {
    let seconds = since.as_secs();
    let (days, left) = (seconds / 86_400, seconds % 86_400);
    // Counted in years that begin in March, so that the day that some have more is their last. The first of
    // March of the year 0 is 719468 days before 1970, and 400 years have 146097.
    let days = days + 719_468;
    let (age, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    let year = (age * 400 + year + next) as u16;
    let mut time = [0; 16];
    time[..2].copy_from_slice(&year.to_le_bytes());
    let parts = [month, date, left / 3600, left / 60 % 60, left % 60];
    for (into, part) in time[2..].iter_mut().zip(parts) {
        *into = part as u8;
    }
    time[8..12].copy_from_slice(&since.subsec_nanos().to_le_bytes());
    time
}

/// What is said when the kernel wants the computer to start again.
pub const ANEW: &str = "it started the computer anew";

/// What is said when it wants the computer to be off.
pub const OFF: &str = "it turned the computer off";

/// What the kernel wants of the computer when it asks for its end, by the first argument.
pub fn end(kind: u64) -> &'static str {
    match kind as u32 {
        2 => OFF,
        _ => ANEW,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{u32_at, u64_at};
    use crate::testing::symbols::{fields, file, member, structure};
    use dsx_memory::Pool;
    use std::time::Duration;

    #[test]
    fn w_fr1_the_time_is_told_as_a_date() {
        let read = |seconds| {
            let time = time(Duration::new(seconds, 5));
            let year = u16::from_le_bytes([time[0], time[1]]);
            assert_eq!(time[8..], [5, 0, 0, 0, 0, 0, 0, 0]);
            (year, time[2..7].to_vec())
        };
        assert_eq!(read(0), (1970, vec![1, 1, 0, 0, 0]));
        assert_eq!(read(951_782_400), (2000, vec![2, 29, 0, 0, 0]));
        assert_eq!(read(951_868_799), (2000, vec![2, 29, 23, 59, 59]));
        assert_eq!(read(1_767_225_599), (2025, vec![12, 31, 23, 59, 59]));
        assert_eq!(read(1_772_323_200), (2026, vec![3, 1, 0, 0, 0]));
    }

    #[test]
    fn w_fr1_the_kernel_finds_a_firmware_with_every_service_and_all_of_memory() {
        let list = |names: &[(u32, &str)]| {
            let members: Vec<_> = names.iter().map(|(at, name)| member(*at, name)).collect();
            fields(&members)
        };
        let symbols = Symbols::read(&file(&[
            list(&[(0, "FirmwareTypeUefi"), (8, "u")]),
            structure(0, 0x1000, 64, "_FIRMWARE_INFORMATION_LOADER_BLOCK"),
            list(&[
                (0, "FirmwareVersion"),
                (8, "VirtualEfiRuntimeServices"),
                (24, "FirmwareResourceList"),
                (40, "EfiMemoryMap"),
                (48, "EfiMemoryMapSize"),
                (52, "EfiMemoryMapDescriptorSize"),
            ]),
            structure(0, 0x1002, 56, "_EFI_FIRMWARE_INFORMATION"),
            list(&[(0, "GetTime"), (8, "SetTime"), (16, "GetVariable")]),
            structure(0, 0x1004, 24, "_VIRTUAL_EFI_RUNTIME_SERVICES"),
        ]))
        .unwrap();
        let memory = Pool::create(16 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let tables = space.take(PAGE, PAGE, Holds::Firmware).unwrap();
        let (handed, resources) = put(&mut space, &symbols, tables).unwrap().unwrap();
        assert_eq!((handed[0], resources), (1, 32));
        let read = |address: u64, len: usize| {
            let at = space.find(address).unwrap().unwrap();
            let mut bytes = vec![0; len];
            memory.read(at, &mut bytes).unwrap();
            bytes
        };
        let table = read(u64_at(&handed, 16).unwrap(), 24);
        let function = |at: usize| read(u64_at(&table, at).unwrap(), 11);
        assert_eq!(function(0)[..2], [0xE5, TIME as u8]);
        assert_eq!(function(8), answers(UNSUPPORTED));
        assert_eq!(function(16), answers(NOT_FOUND));
        let len = u32_at(&handed, 56).unwrap() as usize;
        let map = read(u64_at(&handed, 48).unwrap(), len);
        assert_eq!(u32_at(&handed, 60), Some(ENTRY as u32));
        let mut at = 0;
        for entry in map.chunks(ENTRY) {
            assert_eq!(u64_at(entry, 8), Some(at));
            assert_eq!(u32_at(entry, 0) == Some(TABLES), at == tables);
            at += u64_at(entry, 24).unwrap() * PAGE;
        }
        assert_eq!(at, memory.len());
    }
}
