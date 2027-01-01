# SPDX-License-Identifier: Apache-2.0
"""Reads Mach-O files for x86_64, and makes the dynamic linker's file of a linked program.

Apple's linker writes a file of dyld's kind (MH_DYLINKER), and lld does not. The two differ in the
file's type and in how the start is said: the kernel starts dyld from a thread's registers, and a
program at an offset (LC_MAIN) that dyld reads. Everything else a linked program has already.

Of a library that is passed on lld writes two commands, one that it is needed and one that it is passed
on, and counts it once where a name says which library it is of. dyld refuses a file that names a library
twice, so the first of the two goes (without_doubles()).
"""

import dataclasses
import hashlib
import struct

MAGIC_64 = 0xFEEDFACF
X86_64 = 0x01000007
MH_EXECUTE, MH_DYLIB, MH_DYLINKER = 2, 6, 7
MH_PIE = 0x200000

LC_SYMTAB, LC_UNIXTHREAD, LC_LOAD_DYLIB, LC_ID_DYLIB = 0x2, 0x5, 0xC, 0xD
LC_LOAD_DYLINKER, LC_ID_DYLINKER, LC_SEGMENT_64, LC_CODE_SIGNATURE = 0xE, 0xF, 0x19, 0x1D
LC_LOAD_WEAK_DYLIB, LC_REEXPORT_DYLIB, LC_LOAD_UPWARD_DYLIB = 0x80000018, 0x8000001F, 0x80000023
LC_UUID, LC_RPATH, LC_MAIN, LC_BUILD_VERSION = 0x1B, 0x8000001C, 0x80000028, 0x32
LC_DYLD_CHAINED_FIXUPS = 0x80000034
DEPENDENCIES = (LC_LOAD_DYLIB, LC_LOAD_WEAK_DYLIB, LC_REEXPORT_DYLIB, LC_LOAD_UPWARD_DYLIB)

S_MOD_INIT_FUNC_POINTERS, S_INIT_FUNC_OFFSETS = 0x9, 0x16

HEADER = struct.Struct("<8I")
SEGMENT = struct.Struct("<2I16s4Q4I")
SECTION = struct.Struct("<16s16s2Q8I")
# x86_THREAD_STATE64: 21 registers of 8 bytes, of which rip is the 17th.
THREAD_FLAVOR, THREAD_REGISTERS, THREAD_RIP = 4, 21, 16

SIGNATURE, CODE_DIRECTORY = 0xFADE0CC0, 0xFADE0C02


@dataclasses.dataclass
class Section:
    segment: str
    name: str
    address: int
    size: int
    offset: int
    kind: int


@dataclasses.dataclass
class Segment:
    name: str
    address: int
    size: int
    offset: int
    file_size: int


def text(raw):
    return raw.split(b"\0")[0].decode()


class File:
    def __init__(self, data):
        self.data = data
        magic, processor, _, self.type, count, size, self.flags, _ = HEADER.unpack_from(data)
        if magic != MAGIC_64 or processor != X86_64:
            raise ValueError("not a Mach-O file for x86_64")
        self.commands = []
        self.segments = []
        self.sections = []
        offset = HEADER.size
        for _ in range(count):
            command, length = struct.unpack_from("<2I", data, offset)
            if length < 8 or offset + length > HEADER.size + size:
                raise ValueError(f"a load command at {offset:#x} does not fit")
            self.commands.append((command, data[offset:offset + length]))
            if command == LC_SEGMENT_64:
                self._segment(data, offset)
            offset += length
        self.commands_end = offset

    def _segment(self, data, offset):
        _, _, name, address, size, start, file_size, _, _, sections, _ = SEGMENT.unpack_from(
            data, offset)
        self.segments.append(Segment(text(name), address, size, start, file_size))
        for number in range(sections):
            section, segment, where, length, begin, _, _, _, flags, _, _, _ = SECTION.unpack_from(
                data, offset + SEGMENT.size + number * SECTION.size)
            self.sections.append(
                Section(text(segment), text(section), where, length, begin, flags & 0xFF))

    def named(self, *kinds):
        """The path in each command of these kinds (a library's or the dynamic linker's)."""
        return [text(raw[struct.unpack_from("<I", raw, 8)[0]:])
                for command, raw in self.commands if command in kinds]

    def imports(self):
        """(name, which of the libraries it is of, from 1 on) for each name that dyld is to find."""
        raw = self.one(LC_DYLD_CHAINED_FIXUPS)
        if raw is None:
            return []
        start = struct.unpack_from("<I", raw, 8)[0]
        _, _, imports, symbols, count, kind, packed = struct.unpack_from("<7I", self.data, start)
        if count and (kind != 1 or packed):
            raise ValueError(f"imports of form {kind}, packed as {packed}")
        words = struct.unpack_from(f"<{count}I", self.data, start + imports)
        return [(text(self.data[start + symbols + (word >> 9):][:4096]), word & 0xFF) for word in words]

    def one(self, kind):
        found = [raw for command, raw in self.commands if command == kind]
        return found[0] if len(found) == 1 else None

    def initializers(self):
        return [section for section in self.sections if section.size and section.kind in (
            S_MOD_INIT_FUNC_POINTERS, S_INIT_FUNC_OFFSETS)]

    def entry(self):
        """The address the kernel starts the file at, if a thread's registers say it."""
        raw = self.one(LC_UNIXTHREAD)
        if raw is None:
            return None
        return struct.unpack_from("<Q", raw, 16 + 8 * THREAD_RIP)[0]


def signature(data):
    """Where the code directory of a file's signature is, or None without a signature."""
    raw = File(data).one(LC_CODE_SIGNATURE)
    if raw is None:
        return None
    start = struct.unpack_from("<I", raw, 8)[0]
    magic, _, count = struct.unpack_from(">3I", data, start)
    for number in range(count):
        _, offset = struct.unpack_from(">2I", data, start + 12 + 8 * number)
        if magic == SIGNATURE and struct.unpack_from(">I", data, start + offset)[0] == CODE_DIRECTORY:
            return start + offset
    raise ValueError("the signature has no code directory")


def page_hashes(data, directory):
    """(where a page's hash is, what it should be) for each page the signature covers."""
    first = struct.unpack_from(">I", data, directory + 16)[0]
    count, limit = struct.unpack_from(">2I", data, directory + 28)
    size, kind, _, page = struct.unpack_from("4B", data, directory + 36)
    if (size, kind) != (32, 2):
        raise ValueError("the signature's hashes are not SHA-256")
    for number in range(count):
        begin = number << page
        content = bytes(data[begin:min(begin + (1 << page), limit)])
        yield directory + first + number * size, hashlib.sha256(content).digest()


def signed(data):
    """Whether every page of the file has the hash its signature says."""
    directory = signature(data)
    return directory is not None and all(
        data[where:where + len(digest)] == digest for where, digest in page_hashes(data, directory))


def room_for_commands(file):
    return min(section.offset for section in file.sections if section.offset)


def with_commands(data, commands, kind, flags):
    """The file with other load commands, its type and its flags, and the signature of that."""
    room = room_for_commands(File(data))
    written = b"".join(commands)
    if HEADER.size + len(written) > room:
        raise ValueError("no room for the load commands: link with a larger -headerpad")
    result = bytearray(data)
    magic, processor, part, _, _, _, _, reserved = HEADER.unpack_from(data)
    HEADER.pack_into(result, 0, magic, processor, part, kind, len(commands), len(written), flags, reserved)
    result[HEADER.size:room] = written.ljust(room - HEADER.size, b"\0")
    return result


def sign_pages(data, directory):
    for where, digest in list(page_hashes(data, directory)):
        data[where:where + len(digest)] = digest


def without_doubles(data):
    """The file with one command for a library that it needs and passes on."""
    file = File(data)
    passed_on = set(file.named(LC_REEXPORT_DYLIB))

    def name(raw):
        return text(raw[struct.unpack_from("<I", raw, 8)[0]:])

    commands = [raw for command, raw in file.commands
                if command != LC_LOAD_DYLIB or name(raw) not in passed_on]
    if len(commands) == len(file.commands):
        return data
    result = with_commands(data, commands, file.type, file.flags)
    directory = signature(result)
    if directory is not None:
        sign_pages(result, directory)
    return bytes(result)


def as_dylinker(data):
    """The dynamic linker's file of a program that lld linked."""
    program = File(data)
    if program.type != MH_EXECUTE:
        raise ValueError("not a program")
    if program.named(*DEPENDENCIES):
        raise ValueError("the dynamic linker cannot need a library")
    start = next(segment for segment in program.segments if segment.name == "__TEXT")

    commands = []
    entry = None
    for command, raw in program.commands:
        if command == LC_LOAD_DYLINKER:
            raw = struct.pack("<I", LC_ID_DYLINKER) + raw[4:]
        elif command == LC_MAIN:
            entry = start.address + struct.unpack_from("<Q", raw, 8)[0]
            registers = [0] * THREAD_REGISTERS
            registers[THREAD_RIP] = entry
            state = struct.pack(f"<2I{THREAD_REGISTERS}Q", THREAD_FLAVOR, THREAD_REGISTERS * 2,
                                *registers)
            raw = struct.pack("<2I", LC_UNIXTHREAD, 8 + len(state)) + state
        commands.append(raw)
    if entry is None:
        raise ValueError("the program has no start")
    result = with_commands(data, commands, MH_DYLINKER, program.flags & ~MH_PIE)

    directory = signature(result)
    if directory is None:
        raise ValueError("the program is not signed")
    # The linker says of a program that it is the main one.
    if struct.unpack_from(">I", result, directory + 8)[0] >= 0x20400:
        struct.pack_into(">Q", result, directory + 80, 0)
    sign_pages(result, directory)
    return bytes(result)


def to_dylinker(program, target):
    data = as_dylinker(program.read_bytes())
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(data)
    target.chmod(0o755)
