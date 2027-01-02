# SPDX-License-Identifier: Apache-2.0
"""Whether every indirect branch and every return of a linked kernel goes by tools/branches.s.

    branches.py <llvm-objdump> <linked kernel>

build.sh runs it on what it linked. One that goes by itself is an address that a program can have the
processor guess. Those that may are named here, each with why.
"""

import re
import subprocess
import sys

# The functions themselves, and the return in the host's own process to where it stopped the kernel's code
# (hosted_entry.s, hosted_way_in.s).
OWN = re.compile(
    r"_*(x86_(return|indirect)_thunk|hosted_branches_|hosted_interrupt_return$|hosted_go_on$|branches$)"
)
# What is copied into programs and runs there alone (osfmk/i386/commpage).
OF_PROGRAMS = re.compile(r"_*(commpage_|preempt|backoff|fifo_queue_dummy_symbol$)")
# Where a processor of a real machine comes in and goes out, and its firmware (idt64.s, pal_routines_asm.s).
# No host enters them.
OF_MACHINES = re.compile(r"_*(idt64_|ks_|hi64_|hndl_|L_|trap_|pal_efi_call_in_|ret_to_|return_)")

BRANCH = re.compile(r"\t(?:(?:callq?|jmpq?)\s+\*|(?:lretq?|ret[ql]?)\b)")


def unguarded(lines):
    """Each such instruction outside of those, as (function, instruction), and how many functions there are."""
    found, functions, name = [], 0, ""
    for line in lines:
        if line.endswith(">:\n"):
            name = line[line.index("<") + 1 : -3]
            functions += 1
        elif BRANCH.search(line) and not any(it.match(name) for it in (OWN, OF_PROGRAMS, OF_MACHINES)):
            found.append((name, " ".join(line.split())))
    return found, functions


def main():
    objdump, kernel = sys.argv[1:]
    with subprocess.Popen(
        [objdump, "-d", "--no-show-raw-insn", kernel], stdout=subprocess.PIPE, text=True
    ) as process:
        found, functions = unguarded(process.stdout)
    if process.returncode or functions < 1000:
        sys.exit(f"{kernel} has no code to look at")
    for name, instruction in found[:60]:
        print(f"{name}: {instruction}", file=sys.stderr)
    if found:
        sys.exit(f"{len(found)} branches of the kernel go by no function of tools/branches.s")
    print("the kernel's branches are guarded")


if __name__ == "__main__":
    main()
