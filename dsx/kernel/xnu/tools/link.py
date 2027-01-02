# SPDX-License-Identifier: Apache-2.0
"""Links the kernel with LLVM's linker. The kernel's makefiles call this as their linker.

    link.py <the flags and files the makefiles give>

Of the flags, only the files and the output are taken: the others place the image for a boot
loader and for kernel collections. What of them the kernel itself relies on (segments by name,
their protection and the alignment of some sections) is said again here for LLVM's linker.

Read from the environment:

  DSX_XNU_LLVM        the folder with ld64.lld, llvm-nm and clang
  DSX_XNU_OBJECTS     more object files, between spaces
  DSX_XNU_MACOS       the version of macOS the kernel is of
  DSX_XNU_SOURCE      the folder with <hosted/host_numbers.h>, for branches.s
  DSX_XNU_UNDEFINED   "list" to go on when a symbol that nothing defines is not in undefined.txt

The kernel's exported symbols list aliases (_vm_allocate is _vm_allocate_external), and some of the
kernel's own code calls a function by such a name. The makefiles give the list, and the names
that are asked for are made from it.

Apple does not publish every object the kernel is linked with, and a machine layer that is
being written lacks others. undefined.txt names the functions that nothing defines. Each gets a
body that says its name and ends the kernel. A name that is missing there is an error, so that
nothing goes undefined unseen; the names are written to <output>.undefined.txt.

branches.s is linked first. It has two functions whose addresses are to differ in four bits alone, and only
a linked kernel says how much lies between them. So the kernel is linked once to hear that and once more with
the room that is missing (branch_room).
"""

import os
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent

# What the linker itself defines.
MADE_BY_LINKER = ("section$", "segment$", "__mh_", "___dso_handle", "dyld_stub_binder")

# The first of what the kernel writes. A compartment is given the kernel's memory in pieces of 64 KiB, and
# one with a constant in it only to read: a write beside that would not end there.
PIECE_ALIGNED = [("__DATA", "__percpu")]

PAGE_ALIGNED = [
    ("__TEXT", "__text"),
    ("__DATA", "__common"),
    ("__DATA", "__bss"),
    ("__HIB", "__bootPT"),
    ("__HIB", "__desc"),
    ("__HIB", "__data"),
    ("__HIB", "__const"),
    ("__HIB", "__bss"),
    ("__HIB", "__common"),
]

RENAMED_SECTIONS = [
    ("__DATA", "__const", "__DATA_CONST", "__const"),
    ("__KLD", "__const", "__KLDDATA", "__const"),
    ("__KLD", "__cstring", "__KLDDATA", "__cstring"),
    # The host has one range of the image that is run, and both of these were behind the data. The
    # first is what the kernel gives up once it started: its two pages stay now. The second has the
    # functions that copy and clear memory, in a segment that is data to the linker.
    ("__KLD", "__text", "__TEXT", "__kld_text"),
    ("__HIB", "__text", "__TEXT", "__hib_text"),
]

# As dsx/kernel/linux/arch/hosted/include/asm/branches.h has it, and the four bits with what is behind it there:
# none of them is in the address of the first function.
BRANCHES_APART = 0x104000
BRANCHES_BITS = 0x104104

# The host has one range that is only read as well: __DATA_CONST, right behind the code. The two
# segments for whoever links extensions to the kernel lie behind the data. Nothing here links any, and
# the kernel gives both their memory back or never reads them. The linker takes no word for the other,
# __LINKEDIT, which macho_to_elf.py changes.
PROTECTIONS = [
    ("__PRELINK_TEXT", "r-x"),
    ("__DATA_CONST", "r--"),
    ("__KLDDATA", "rw-"),
    ("__LINKINFO", "rw-"),
]


def parse(arguments):
    objects, output, symbolsets, aliases = [], None, None, None
    rest = iter(arguments)
    for argument in rest:
        if argument == "-filelist":
            objects += pathlib.Path(next(rest)).read_text().split()
        elif argument == "-o":
            output = next(rest)
        elif argument == "-arch":
            next(rest)
        elif argument.startswith("-Wl,-sectcreate,__LINKINFO,__symbolsets,"):
            symbolsets = argument.rsplit(",", 1)[1]
        elif argument.startswith("-Wl,-alias_list,"):
            aliases = argument.rsplit(",", 1)[1]
        elif not argument.startswith("-") and argument.endswith(".o"):
            objects.append(argument)
    if not output or not symbolsets or not aliases:
        sys.exit("link.py: this is not a link of the kernel")
    return objects, output, symbolsets, aliases


def symbols(llvm, listed):
    """The names the objects define for each other, and those they ask for."""
    out = subprocess.run(
        [llvm / "llvm-nm", "--extern-only", "--format=posix", f"@{listed}"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    defined, wanted = set(), set()
    for line in out.splitlines():
        parts = line.split()
        if len(parts) < 2 or len(parts[1]) != 1:
            continue
        (wanted if parts[1] in "Uwv" else defined).add(parts[0])
    return defined, wanted


def stub(name):
    return f"""
	.globl	"{name}"
	.align	4, 0x90
"{name}":
	andq	$-16, %rsp
	leaq	1f(%rip), %rdi
	call	_hosted_not_yet
	ud2
1:	.asciz	"{name.removeprefix('_')}"
"""


def branch_room(forget, branches, begins, gap):
    """How much room is to be before the first function and before the sets, or None when what lies between
    them is too long. `forget` and `branches` are where they came to lie with the room `begins` and `gap`."""
    without = forget - begins
    first = without
    while first & BRANCHES_BITS:
        first = (first | 0xFFF) + 1
    # What lies between is as long wherever it begins, but for what aligns it: the next link says.
    between = branches - gap - forget
    if between > BRANCHES_APART:
        return None
    return first - without, BRANCHES_APART - between


def sections_at(path):
    """Where the sections with the branches are in the map that the linker wrote."""
    found = {}
    with open(path, errors="replace") as file:
        for line in file:
            words = line.split()
            if len(words) == 4 and words[2] == "__TEXT":
                found[words[3]] = int(words[0], 16)
            if line.startswith("# Symbols:"):
                break
    return found["__branch_forget"], found["__branches"]


def main():
    objects, output, symbolsets, aliases = parse(sys.argv[1:])
    # The makefiles take a file that is there for a kernel that is linked.
    pathlib.Path(output).unlink(missing_ok=True)
    objects += os.environ.get("DSX_XNU_OBJECTS", "").split()
    llvm = pathlib.Path(os.environ["DSX_XNU_LLVM"])
    macos = os.environ["DSX_XNU_MACOS"]

    listed = f"{output}.objects"
    pathlib.Path(listed).write_text("".join(f"{path}\n" for path in objects))
    defined, wanted = symbols(llvm, listed)

    branches = f"{output}.branches.o"

    def assemble(begins=0, gap=0, without=()):
        subprocess.run(
            [llvm / "clang", f"--target=x86_64-apple-macos{macos}", "-x", "assembler-with-cpp"]
            + [f"-I{os.environ['DSX_XNU_SOURCE']}", f"-DBEGINS={begins}", f"-DGAP={gap}", *without]
            + ["-c", HERE / "branches.s", "-o", branches],
            check=True,
        )

    assemble()
    own = f"{output}.branches"
    pathlib.Path(own).write_text(f"{branches}\n")
    defined |= symbols(llvm, own)[0]
    # A line is what a name stands for, and the name.
    named = [line.split() for line in pathlib.Path(aliases).read_text().splitlines() if line]
    named = [
        (symbol, name) for symbol, name in named if name in wanted - defined and symbol in defined
    ]
    defined |= {name for _, name in named}
    undefined = sorted(
        name for name in wanted - defined if not name.startswith(MADE_BY_LINKER)
    )
    pathlib.Path(f"{output}.undefined.txt").write_text("".join(f"{n}\n" for n in undefined))
    known = {
        line
        for line in (HERE / "undefined.txt").read_text().splitlines()
        if line and not line.startswith("#")
    }
    new = [name for name in undefined if name not in known]
    if new:
        print(f"{len(new)} symbols that nothing defines are not in tools/undefined.txt:", file=sys.stderr)
        print("".join(f"  {name}\n" for name in new), end="", file=sys.stderr)
        if os.environ.get("DSX_XNU_UNDEFINED") != "list":
            sys.exit(1)

    stubs = pathlib.Path(f"{output}.stubs.s")
    stubs.write_text("	.text\n" + "".join(stub(name) for name in undefined))
    stubs_object = f"{output}.stubs.o"
    subprocess.run(
        [llvm / "clang", f"--target=x86_64-apple-macos{macos}", "-c", stubs, "-o", stubs_object],
        check=True,
    )
    empty = pathlib.Path(f"{output}.empty")
    empty.write_bytes(b"")

    command = [llvm / "ld64.lld", "-arch", "x86_64", "-platform_version", "macos", macos, macos]
    command += ["-execute", "-pie", "-e", "_hosted_start", "-pagezero_size", "0"]
    # Every address in the image is then a rebase of one kind, which macho_to_elf.py reads.
    command += ["-no_fixup_chains", "-no_exported_symbols"]
    for segment, section in PAGE_ALIGNED:
        command += ["-sectalign", segment, section, "0x1000"]
    for segment, section in PIECE_ALIGNED:
        command += ["-sectalign", segment, section, "0x10000"]
    for renamed in RENAMED_SECTIONS:
        command += ["-rename_section", *renamed]
    for symbol, name in named:
        command += ["-alias", symbol, name]
    for segment, protection in PROTECTIONS:
        command += ["-segprot", segment, protection, protection]
    command += ["-sectcreate", "__PRELINK_TEXT", "__text", empty]
    command += ["-sectcreate", "__PRELINK_INFO", "__info", empty]
    command += ["-sectcreate", "__LINKINFO", "__symbolsets", symbolsets]
    # First, so that its sections are in the order it has them in.
    command += ["-map", f"{output}.map", branches, "-filelist", listed, stubs_object, "-o", output]

    def link(begins, gap, without):
        assemble(begins, gap, without)
        ended = subprocess.run(command).returncode
        if ended:
            sys.exit(ended)
        return sections_at(f"{output}.map")

    # What lies between the two is of use there. A kernel with more of it has less of it there.
    for without in ([], ["-DWITHOUT_CONSTANTS=1"], ["-DWITHOUT_CONSTANTS=1", "-DWITHOUT_STRINGS=1"]):
        room = (0, 0)
        for _ in range(4):
            forget, sets = link(*room, without)
            if not forget & BRANCHES_BITS and sets - forget == BRANCHES_APART:
                return
            room = branch_room(forget, sets, *room)
            if room is None:
                break
    pathlib.Path(output).unlink(missing_ok=True)
    sys.exit("link.py: the functions that the kernel's branches go by are not where they have to be")


if __name__ == "__main__":
    main()
