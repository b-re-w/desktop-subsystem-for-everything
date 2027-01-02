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

/// How often an interrupt goes round all processors of the kernel of [`together`].
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub const ROUNDS: u32 = 100;

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
std::arch::global_asm!(
    ".globl dsw_nt_together",
    ".globl dsw_nt_together_end",
    // What is kept in the data: the tables of segments and gates at 0x300 and 0x310, how many processors there are at
    // 0x320, how many of the others began, how often one was interrupted, and at 0x330 a bit for each that was.
    ".balign 16",
    "dsw_nt_together:",
    "lea r12, [rip + dsw_nt_together]",
    "add r12, 0x1000",
    // A page of the stack that nothing uses is led to one place of memory after the other, by the way on which the
    // tables lead to themselves.
    "mov rbx, rsp",
    "and rbx, -4096",
    "sub rbx, 0x2000",
    "mov rax, rbx",
    "shl rax, 16",
    "shr rax, 25",
    "movabs r13, 0xFFFFF68000000000",
    "add r13, rax",
    // Tables of its own in the first MiB, which is free for this. They have the kernel's addresses, and from the address
    // 0 on and from 1 << 39 on the first 2 MiB of memory and behind them the interrupt controller.
    "mov qword ptr [r13], 0xB003",
    "invlpg [rbx]",
    "mov qword ptr [rbx], 0x83",
    "mov eax, 0xFEE0009B",
    "mov [rbx + 8], rax",
    "mov qword ptr [r13], 0xA003",
    "invlpg [rbx]",
    "mov qword ptr [rbx], 0xB003",
    "mov qword ptr [r13], 0x9003",
    "invlpg [rbx]",
    "movabs rsi, 0xFFFFF6FB7DBED000",
    "mov rdi, rbx",
    "mov ecx, 512",
    "cld",
    "rep movsq",
    "mov qword ptr [rbx], 0xA003",
    "mov qword ptr [rbx + 8], 0xA003",
    // Where the others begin: the page 8.
    "mov qword ptr [r13], 0x8003",
    "invlpg [rbx]",
    "lea rsi, [rip + 20f]",
    "mov rdi, rbx",
    "mov ecx, 0x100",
    "rep movsb",
    "lea rax, [rip + 30f]",
    "mov [rbx + 0xC0], rax",
    "mov eax, 0x9000",
    "mov cr3, rax",
    "sgdt [r12 + 0x300]",
    "sidt [r12 + 0x310]",
    // The gate of the interrupt 0x40.
    "mov rdi, [r12 + 0x312]",
    "add rdi, 0x400",
    "lea rax, [rip + 40f]",
    "mov [rdi], ax",
    "mov word ptr [rdi + 2], 0x10",
    "mov word ptr [rdi + 4], 0x8E00",
    "shr rax, 16",
    "mov [rdi + 6], ax",
    "shr rax, 16",
    "mov [rdi + 8], rax",
    "movabs r15, 0x8000200000",
    "mov dword ptr [r15 + 0xF0], 0x1FF",
    // How many there are, as the processor says it.
    "mov eax, 0xB",
    "mov ecx, 1",
    "cpuid",
    "mov [r12 + 0x320], ebx",
    // All but this one are to be as new, and to begin at that page.
    "mov dword ptr [r15 + 0x300], 0xC4500",
    "mov dword ptr [r15 + 0x300], 0xC4608",
    "2:",
    "pause",
    "mov eax, [r12 + 0x324]",
    "inc eax",
    "cmp eax, [r12 + 0x320]",
    "jne 2b",
    // An interrupt goes round: each has the next one have it.
    "mov ebx, [r12 + 0x320]",
    "imul ebx, ebx, {ROUNDS}",
    "call 50f",
    "3:",
    "cli",
    "cmp [r12 + 0x328], ebx",
    "jae 4f",
    "sti",
    "hlt",
    "jmp 3b",
    "4:",
    "mov rax, [r12 + 0x330]",
    "shl rax, 32",
    "mov ecx, [r12 + 0x324]",
    "lea rax, [rax + rcx + 1]",
    "out 0xF4, al",
    "5:",
    "hlt",
    "jmp 5b",
    // One of the others with 16 bits, at 0x8000: with these tables it is one of 64 bits at once.
    ".balign 16",
    ".code16",
    "20:",
    "cli",
    "mov ax, cs",
    "mov ds, ax",
    // `lgdt [0xA0]`
    ".byte 0x0F, 0x01, 0x16, 0xA0, 0x00",
    "mov eax, 0x620",
    "mov cr4, eax",
    "mov eax, 0x9000",
    "mov cr3, eax",
    "mov ecx, 0xC0000080",
    "mov eax, 0x901",
    "xor edx, edx",
    "wrmsr",
    "mov eax, 0x80050033",
    "mov cr0, eax",
    // To 0x8060, with the segment 8.
    ".byte 0x66, 0xEA",
    ".long 0x8060",
    ".word 8",
    ".org 20b + 0x60, 0xCC",
    ".code64",
    "mov eax, 0x10",
    "mov ss, ax",
    "mov ds, ax",
    "mov es, ax",
    "mov rax, [0x80C0]",
    "jmp rax",
    ".org 20b + 0x80, 0xCC",
    ".quad 0, 0x00209B0000000000, 0x00CF93000000FFFF, 0",
    // Its last byte, and where it is.
    ".word 23",
    ".long 0x8080",
    ".org 20b + 0x100, 0",
    // It goes on here, at the kernel's addresses, with the kernel's segments and gates and a stack of its own.
    "30:",
    "lea r12, [rip + dsw_nt_together]",
    "add r12, 0x1000",
    "movabs r15, 0x8000200000",
    "mov eax, [r15 + 0x20]",
    "shr eax, 24",
    "shl eax, 12",
    "movabs rsp, 0x8000010000",
    "add rsp, rax",
    "lgdt [r12 + 0x300]",
    "lidt [r12 + 0x310]",
    "push 0x10",
    "lea rax, [rip + 31f]",
    "push rax",
    "retfq",
    "31:",
    "mov eax, 0x18",
    "mov ss, ax",
    "mov dword ptr [r15 + 0xF0], 0x1FF",
    "lock inc dword ptr [r12 + 0x324]",
    "32:",
    "sti",
    "hlt",
    "jmp 32b",
    // The interrupt.
    ".balign 16",
    "40:",
    "push rax",
    "push rcx",
    "push r12",
    "push r15",
    "lea r12, [rip + dsw_nt_together]",
    "add r12, 0x1000",
    "movabs r15, 0x8000200000",
    "mov eax, [r15 + 0x20]",
    "shr eax, 24",
    "lock bts [r12 + 0x330], rax",
    "mov eax, 1",
    "lock xadd [r12 + 0x328], eax",
    "inc eax",
    "mov dword ptr [r15 + 0xB0], 0",
    "mov ecx, [r12 + 0x320]",
    "imul ecx, ecx, {ROUNDS}",
    "cmp eax, ecx",
    "jae 41f",
    "call 50f",
    "41:",
    "pop r15",
    "pop r12",
    "pop rcx",
    "pop rax",
    "iretq",
    // Has the next processor be interrupted, and behind the last one the first.
    "50:",
    "mov eax, [r15 + 0x20]",
    "shr eax, 24",
    "inc eax",
    "xor ecx, ecx",
    "cmp eax, [r12 + 0x320]",
    "cmove eax, ecx",
    "shl eax, 24",
    "mov [r15 + 0x310], eax",
    "mov dword ptr [r15 + 0x300], 0x4040",
    "ret",
    "dsw_nt_together_end:",
    ROUNDS = const ROUNDS,
);

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
extern "C" {
    static dsw_nt_together: u8;
    static dsw_nt_together_end: u8;
}

/// The code of a kernel that has all processors begin and an interrupt go round them [`ROUNDS`] times. It ends with how many
/// they are in the lower half, and with a bit for each that was interrupted in the upper one.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub fn together() -> Vec<u8> {
    let (begin, end) = (&raw const dsw_nt_together, &raw const dsw_nt_together_end);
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
