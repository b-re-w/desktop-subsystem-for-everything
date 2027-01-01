# SPDX-License-Identifier: Apache-2.0
"""Tests of tools/macho.py with a small program made here."""

import pathlib
import struct
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "tools"))

import macho  # noqa: E402

PAGE = 4096


def command(kind, body):
    body += b"\0" * (-len(body) % 8)
    return struct.pack("<2I", kind, 8 + len(body)) + body


def program(library=None, room=PAGE):
    """A program as lld writes it: two pages, of which the second holds the code, and a signature."""
    code = b"\xf4" * 16
    limit = PAGE * 2
    section = macho.SECTION.pack(b"__text", b"__TEXT", PAGE, len(code), room, 0, 0, 0, 0, 0, 0, 0)
    segment = struct.pack("<16s4Q4I", b"__TEXT", 0, limit, 0, limit, 5, 5, 1, 0)
    commands = [
        command(macho.LC_SEGMENT_64, segment + section),
        command(macho.LC_LOAD_DYLINKER, struct.pack("<I", 12) + b"/usr/lib/dyld\0"),
        command(macho.LC_MAIN, struct.pack("<2Q", PAGE + 4, 0)),
        command(macho.LC_CODE_SIGNATURE, struct.pack("<2I", limit, 512)),
    ]
    if library:
        commands.append(command(macho.LC_LOAD_DYLIB, struct.pack("<4I", 24, 0, 0, 0) + library))
    written = b"".join(commands)
    header = macho.HEADER.pack(macho.MAGIC_64, macho.X86_64, 3, macho.MH_EXECUTE, len(commands),
                               len(written), 0x85 | macho.MH_PIE, 0)
    data = bytearray((header + written).ljust(PAGE, b"\0") + code.ljust(PAGE, b"\0"))
    directory = struct.pack(">9I4B4I4Q", macho.CODE_DIRECTORY, 88 + 64, 0x20400, 0x20002, 88, 88, 0,
                            2, limit, 32, 2, 0, 12, 0, 0, 0, 0, 0, 0, limit, 1)
    data += struct.pack(">5I", macho.SIGNATURE, 20 + len(directory) + 64, 1, 0, 20)
    data += directory + bytes(64)
    where = macho.signature(data)
    for place, digest in list(macho.page_hashes(data, where)):
        data[place:place + 32] = digest
    return bytes(data)


class Dylinker(unittest.TestCase):
    def test_the_program_made_here_is_signed(self):
        self.assertTrue(macho.signed(program()))

    def test_a_program_becomes_the_dynamic_linker(self):
        made = macho.File(macho.as_dylinker(program()))
        self.assertEqual(made.type, macho.MH_DYLINKER)
        self.assertEqual(made.named(macho.LC_ID_DYLINKER), ["/usr/lib/dyld"])
        self.assertEqual(made.named(macho.LC_LOAD_DYLINKER), [])
        self.assertIsNone(made.one(macho.LC_MAIN))
        self.assertEqual(made.entry(), PAGE + 4)
        self.assertFalse(made.flags & macho.MH_PIE)

    def test_only_its_commands_and_its_signature_change(self):
        before, after = program(), macho.as_dylinker(program())
        self.assertEqual(len(before), len(after))
        self.assertEqual(before[PAGE:PAGE * 2], after[PAGE:PAGE * 2])

    def test_the_signature_is_of_the_new_file(self):
        self.assertTrue(macho.signed(macho.as_dylinker(program())))

    def test_a_changed_page_is_seen(self):
        data = bytearray(macho.as_dylinker(program()))
        data[PAGE] ^= 1
        self.assertFalse(macho.signed(data))

    def test_a_program_that_needs_a_library_is_refused(self):
        with self.assertRaisesRegex(ValueError, "cannot need a library"):
            macho.as_dylinker(program(library=b"/usr/lib/libSystem.B.dylib\0"))

    def test_no_room_for_the_commands_is_said(self):
        with self.assertRaisesRegex(ValueError, "headerpad"):
            macho.as_dylinker(program(room=400))


class Doubles(unittest.TestCase):
    def libraries(self, *kinds):
        """A file that needs two libraries, the first as each of `kinds` says."""
        def needs(kind, name):
            return command(kind, struct.pack("<4I", 24, 0, 0, 0) + name + b"\0")
        file = macho.File(program())
        added = [needs(kind, b"/usr/lib/one") for kind in kinds] + [needs(macho.LC_LOAD_DYLIB, b"/usr/lib/two")]
        return bytes(macho.with_commands(
            file.data, [raw for _, raw in file.commands] + added, file.type, file.flags))

    def test_a_library_that_is_passed_on_is_named_once(self):
        made = macho.without_doubles(self.libraries(macho.LC_LOAD_DYLIB, macho.LC_REEXPORT_DYLIB))
        file = macho.File(made)
        self.assertEqual(file.named(*macho.DEPENDENCIES), ["/usr/lib/one", "/usr/lib/two"])
        self.assertEqual(file.named(macho.LC_REEXPORT_DYLIB), ["/usr/lib/one"])
        self.assertTrue(macho.signed(made))

    def test_a_file_without_such_a_library_stays_as_it_is(self):
        data = self.libraries(macho.LC_LOAD_DYLIB)
        self.assertIs(macho.without_doubles(data), data)


if __name__ == "__main__":
    unittest.main()
