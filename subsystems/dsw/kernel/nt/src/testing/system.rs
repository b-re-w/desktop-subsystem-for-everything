//! An installed system of the tests' own: a kernel in a program file with its library and drivers, the symbols that
//! belong to it, and the settings and lists that a start reads.

use super::program::{Gives, Program, CODE, DATA};
use super::symbols::{self, enumeration, fields, member, structure};
use super::Files;
use crate::made;
use crate::release::SUPPORTED;
use crate::space::Holds;
use crate::start::KERNEL_FILE;
use std::path::{Path, PathBuf};

/// Where the kernel's file wants to be.
pub const BASE: u64 = 0x1_4000_0000;

/// The kernel whose code is `code`, with what it needs beside it.
pub fn kernel(code: Vec<u8>) -> Files {
    // The form, the version, the release, and how long the two structures are.
    let expects: [u32; 6] = [0, 10, 0, 0x0A00_0010, 192, 80];
    let own = Program {
        base: BASE,
        code,
        data: vec![
            (0x100, (BASE + u64::from(DATA)).to_le_bytes().to_vec()),
            (
                0x200,
                expects.iter().flat_map(|it| it.to_le_bytes()).collect(),
            ),
        ],
        addresses: vec![DATA + 0x100],
        exports: vec![("NtImageInfo", Gives::At(DATA + 0x200))],
        imports: vec![("hal.dll", vec!["Twice"])],
        symbols: Some(symbols::ID),
        cookie: None,
        choices: Vec::new(),
    };
    // `lea rax, [rcx + rcx]`, `ret`.
    let hal = Program {
        base: 0x1_8000_0000,
        code: vec![0x48, 0x8D, 0x04, 0x09, 0xC3],
        exports: vec![("Twice", Gives::At(CODE))],
        ..Program::default()
    };
    let driver = Program {
        base: 0x1_8000_0000,
        code: vec![0xC3],
        imports: vec![
            ("ntoskrnl.exe", vec!["NtImageInfo"]),
            ("shared.sys", vec!["Shared"]),
        ],
        ..Program::default()
    };
    let shared = Program {
        base: 0x1_8000_0000,
        code: vec![0xC3],
        exports: vec![("Shared", Gives::At(CODE))],
        ..Program::default()
    };
    let files = [
        (KERNEL_FILE, own.file()),
        ("hal.dll", hal.file()),
        ("own.sys", driver.file()),
        ("shared.sys", shared.file()),
    ];
    Files(files.into())
}

/// Structures of our own, with the names of the fields that are filled in.
pub fn structures() -> Vec<u8> {
    let list = |names: &[(u32, &str)]| {
        let members: Vec<_> = names.iter().map(|(at, name)| member(*at, name)).collect();
        fields(&members)
    };
    let kinds: Vec<_> = (Holds::ALL.iter().zip(1..))
        .map(|(holds, number)| enumeration(number, holds.name()))
        .collect();
    symbols::file(&[
        list(&[
            (0, "OsMajorVersion"),
            (4, "OsMinorVersion"),
            (8, "Size"),
            (12, "OsLoaderSecurityVersion"),
            (16, "LoadOrderListHead"),
            (32, "MemoryDescriptorListHead"),
            (48, "BootDriverListHead"),
            (176, "CoreDriverListHead"),
            (64, "KernelStack"),
            (72, "RegistryLength"),
            (80, "RegistryBase"),
            (88, "ArcBootDeviceName"),
            (96, "ArcHalDeviceName"),
            (104, "NtBootPathName"),
            (112, "NtHalPathName"),
            (120, "LoadOptions"),
            (128, "NlsData"),
            (136, "ArcDiskInformation"),
            (144, "Extension"),
            (152, "Prcb"),
            (160, "Process"),
            (168, "ConfigurationRoot"),
        ]),
        structure(0, 0x1000, 192, "_LOADER_PARAMETER_BLOCK"),
        list(&[
            (0, "Size"),
            (20, "KernelLargeStackSize"),
            (24, "MajorRelease"),
            (32, "AttachedHives"),
            (48, "EmInfFileImage"),
            (56, "EmInfFileSize"),
            (64, "DrvDBImage"),
            (72, "DrvDBSize"),
        ]),
        structure(0, 0x1002, 80, "_LOADER_PARAMETER_EXTENSION"),
        list(&[
            (0, "AnsiCodePageData"),
            (8, "OemCodePageData"),
            (16, "UnicodeCaseTableData"),
        ]),
        structure(0, 0x1004, 24, "_NLS_DATA_BLOCK"),
        list(&[
            (0, "InLoadOrderLinks"),
            (48, "DllBase"),
            (56, "EntryPoint"),
            (64, "SizeOfImage"),
            (72, "FullDllName"),
            (88, "BaseDllName"),
            (104, "Flags"),
            (108, "LoadCount"),
        ]),
        structure(0, 0x1006, 160, "_KLDR_DATA_TABLE_ENTRY"),
        list(&[
            (0, "ListEntry"),
            (16, "MemoryType"),
            (24, "BasePage"),
            (32, "PageCount"),
        ]),
        structure(0, 0x1008, 40, "_MEMORY_ALLOCATION_DESCRIPTOR"),
        fields(&kinds),
        symbols::numbers(0x100A, "_TYPE_OF_MEMORY"),
        list(&[
            (0, "GdtBase"),
            (8, "TssBase"),
            (24, "Self"),
            (32, "CurrentPrcb"),
            (56, "IdtBase"),
            (384, "Prcb"),
        ]),
        structure(0, 0x100C, 512, "_KPCR"),
        list(&[
            (0, "Idt"),
            (4096, "Tss"),
            (4208, "KernelGsBase"),
            (4216, "IdleStack"),
            (12208, "Gdt"),
        ]),
        structure(0, 0x100E, 20480, "_KPROCESSOR_DESCRIPTOR_AREA"),
        list(&[
            (0, "Parent"),
            (8, "Child"),
            (24, "ComponentEntry"),
            (64, "ConfigurationData"),
        ]),
        structure(0, 0x1010, 72, "_CONFIGURATION_COMPONENT_DATA"),
        list(&[
            (0, "Class"),
            (4, "Type"),
            (20, "AffinityMask"),
            (24, "ConfigurationDataLength"),
            (28, "IdentifierLength"),
            (32, "Identifier"),
        ]),
        structure(0, 0x1012, 40, "_CONFIGURATION_COMPONENT"),
    ])
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
std::arch::global_asm!(
    ".globl dsw_nt_starts",
    ".globl dsw_nt_starts_end",
    // The start, with what it is handed in rcx: the number of what was wrong, or 100 and more.
    ".balign 16",
    "dsw_nt_starts:",
    "lea r12, [rip + dsw_nt_starts]",
    "add r12, 0x1000",
    "mov r14, rcx",
    "mov r15d, 1",
    "cmp [r12 + 0x100], r12",
    "jne 9f",
    // What another library gives.
    "mov r15d, 2",
    "mov ecx, 21",
    "call qword ptr [r12]",
    "cmp rax, 42",
    "jne 9f",
    // What was handed, at the kernel's addresses.
    "mov r15d, 3",
    "cmp dword ptr [r14], 10",
    "jne 9f",
    // The top table leads to itself.
    "mov r15d, 4",
    "movabs rbx, 0xFFFFF6FB7DBED000",
    "mov rbx, [rbx + 0x1ED * 8]",
    "mov rax, cr3",
    "xor rbx, rax",
    "shr rbx, 12",
    "shl rbx, 25",
    "jnz 9f",
    // Its processor says nothing of a hypervisor, and answers for one's leaf as for the one behind it,
    // which nobody has either.
    "mov r15d, 5",
    "mov eax, 1",
    "cpuid",
    "bt ecx, 31",
    "jc 9f",
    "mov eax, 0x40000000",
    "xor ecx, ecx",
    "cpuid",
    "mov r13d, eax",
    "mov r12d, ebx",
    "mov eax, 0x4FFFFFFF",
    "xor ecx, ecx",
    "cpuid",
    "cmp eax, r13d",
    "jne 9f",
    "cmp ebx, r12d",
    "jne 9f",
    // A port that nothing is at, and a register that every processor has.
    "mov r15d, 6",
    "mov edx, 0x71",
    "in al, dx",
    "cmp al, 0xFF",
    "jne 9f",
    "mov ecx, 0x8B",
    "rdmsr",
    "mov r15d, 100",
    "9:",
    "mov rax, r15",
    "out 0xF4, al",
    "2:",
    "hlt",
    "jmp 2b",
    "dsw_nt_starts_end:",
);

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
extern "C" {
    static dsw_nt_starts: u8;
    static dsw_nt_starts_end: u8;
}

/// The code of a kernel that looks at what it is handed, and ends with 100 when all of that is as it is to be.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub fn starts() -> Vec<u8> {
    let (begin, end) = (&raw const dsw_nt_starts, &raw const dsw_nt_starts_end);
    // SAFETY: two labels of one piece of code, which is never written.
    unsafe { std::slice::from_raw_parts(begin, end.offset_from(begin) as usize) }.to_vec()
}

/// Writes a whole system whose kernel has the code `code` into `folder`, as one is installed. Where the kernel's file of
/// symbols is.
pub fn install(folder: &Path, code: Vec<u8>) -> std::io::Result<PathBuf> {
    let put = |below: &str, name: &str, bytes: &[u8]| {
        let below = folder.join(below);
        std::fs::create_dir_all(&below)?;
        std::fs::write(below.join(name), bytes)
    };
    for (name, bytes) in &kernel(code).0 {
        put("System32", name, bytes)?;
    }
    for (name, len) in [("c_1252.nls", 16), ("c_437.nls", 16), ("l_intl.nls", 5000)] {
        put("System32", name, &vec![1; len])?;
    }
    put("System32/config", "SYSTEM", &made::system())?;
    put(
        "System32/config",
        "SOFTWARE",
        &made::software(&SUPPORTED[0]),
    )?;
    put("INF", "errata.inf", b"computers")?;
    put("apppatch", "drvmain.sdb", b"drivers")?;
    let symbols = folder.join("own.pdb");
    std::fs::write(&symbols, structures())?;
    Ok(symbols)
}
