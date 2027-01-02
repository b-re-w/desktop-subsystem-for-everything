//! The seccomp filter that Android has every program of an app under, for tests that run on any host whose kernel is
//! Linux: it is the kernel's rule, and the same there.

pub mod calls;

use dsx_syscall::pass::{bpf, Instruction, Processor};

/// The filter, as Android's zygote gives it to the process of an app (`libc/seccomp/seccomp_policy.cpp` of bionic): a
/// call that is not on the list raises SIGSYS. Android's own also looks at calls of 32 bits, which no program here
/// makes, and lets an app's process name no other user, which needs a privilege here anyway.
pub fn filter(processor: Processor) -> Vec<Instruction> {
    const LOAD: u16 = bpf::LD | bpf::W | bpf::ABS;
    const RETURN: u16 = bpf::RET | bpf::K;
    const ALLOW: u32 = 0x7fff_0000;
    const TRAP: u32 = 0x0003_0000;
    let (arch, runs) = match processor {
        Processor::X86_64 => (0xc000_003e, calls::X86_64),
        Processor::Arm64 => (0xc000_00b7, calls::ARM64),
    };
    let mut filter = vec![
        Instruction::statement(LOAD, 4),
        Instruction::jump(bpf::JMP | bpf::JEQ | bpf::K, arch, 1, 0),
        Instruction::statement(RETURN, TRAP),
        Instruction::statement(LOAD, 0),
    ];
    for &(first, last) in runs {
        filter.extend([
            Instruction::jump(bpf::JMP | bpf::JGE | bpf::K, first, 0, 2),
            Instruction::jump(bpf::JMP | bpf::JGT | bpf::K, last, 1, 0),
            Instruction::statement(RETURN, ALLOW),
        ]);
    }
    filter.push(Instruction::statement(RETURN, TRAP));
    filter
}
