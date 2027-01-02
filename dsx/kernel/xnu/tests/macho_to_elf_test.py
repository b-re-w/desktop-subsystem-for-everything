# SPDX-License-Identifier: Apache-2.0
"""Checks tools/macho_to_elf.py on a small kernel made by hand, and what is said of its branches.

    uv run --no-project python dsx/kernel/xnu/tests/macho_to_elf_test.py
"""

import importlib.util
import pathlib
import struct
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent


def module(path):
    spec = importlib.util.spec_from_file_location(path.stem, path)
    made = importlib.util.module_from_spec(spec)
    sys.modules[path.stem] = made
    spec.loader.exec_module(made)
    return made


macho_to_elf = module(HERE.parent / "tools" / "macho_to_elf.py")
link = module(HERE.parent / "tools" / "link.py")
branches = module(HERE / "branches.py")


def segment(name, address, size, offset, in_file, protection, sections=()):
    out = struct.pack(
        "<2I16s4Q4I",
        0x19,
        72 + 80 * len(sections),
        name,
        address,
        size,
        offset,
        in_file,
        protection,
        protection,
        len(sections),
        0,
    )
    for section, at, length, where, flags in sections:
        out += struct.pack("<16s16s2Q8I", section, name, at, length, where, 0, 0, 0, flags, 0, 0, 0)
    return out


SETS = b"".join(struct.pack("<I", kind) + bytes(0x6FC) for kind in range(4))
BRANCHES = ((b"__branches", 0x1200, 0x700, 0x3000, 0x80000400), (b"__branch_sets", 0x2400, 0x1C00, 0x3000, 0))


def kernel(rebase, bind=0, more=(), branches=BRANCHES):
    """__TEXT with code at 0x1000, __DATA with two pointers and a zero filled part."""
    commands = [
        segment(b"__TEXT", 0, 0x4000, 0, 0x2000, 5, [(b"__text", 0x1000, 4, 0x1000, 0x80000400), *branches]),
        segment(
            b"__DATA",
            0x4000,
            0x3000,
            # The section begins later in memory than its place in the file says.
            0x2000,
            0x1000,
            3,
            [(b"__data", 0x5000, 24, 0x2000, 0), (b"__bss", 0x6000, 0x800, 0, 1)],
        ),
        segment(b"__LINKEDIT", 0x7000, 0x1000, 0x4C00, len(rebase), 1),
        struct.pack("<12I", 0x80000022, 48, 0x4C00, len(rebase), 0, bind, 0, 0, 0, 0, 0, 0),
        struct.pack("<2I2Q", 0x80000028, 24, 0x1000, 0),
        *(
            segment(name, address, 0x1000, 0, 0, protection, sections)
            for name, address, protection, *sections in more
        ),
    ]
    body = b"".join(commands)
    out = bytearray(0x4C00 + len(rebase))
    struct.pack_into("<8I", out, 0, 0xFEEDFACF, 0x01000007, 3, 2, len(commands), len(body), 0, 0)
    out[32 : 32 + len(body)] = body
    out[0x1000:0x1004] = b"\x0f\x0b\x0f\x0b"
    struct.pack_into("<3Q", out, 0x2000, 0x1000, 7, 0x6000)
    out[0x3000:0x4C00] = SETS
    out[0x4C00:] = rebase
    return bytes(out)


# Pointers, segment 1 at 0x1000, one and then the one after the next.
REBASE = bytes([0x11, 0x21, 0x80, 0x20, 0x70, 0x08, 0x51, 0x00])


def load(image, address):
    """What dsx/kernel/image.rs does with an image."""
    entry, table = struct.unpack_from("<2Q", image, 24)
    count = struct.unpack_from("<H", image, 56)[0]
    memory, dynamic, note = bytearray(1 << 20), None, None
    for index in range(count):
        kind, _, offset, at, _, in_file, size, _ = struct.unpack_from("<2I6Q", image, table + 56 * index)
        if kind == 1:
            memory[at : at + in_file] = image[offset : offset + in_file]
        elif kind == 2:
            dynamic = (at, size)
        elif kind == 4:
            note = image[offset : offset + in_file]
    values = {}
    for at in range(dynamic[0], sum(dynamic), 16):
        key, value = struct.unpack_from("<2Q", memory, at)
        if key == 0:
            break
        values[key] = value
    assert values[9] == 24
    for at in range(values[7], values[7] + values[8], 24):
        place, kind, addend = struct.unpack_from("<3Q", memory, at)
        assert kind == 8
        struct.pack_into("<Q", memory, place, address + addend)
    return memory, entry, note


class Image(unittest.TestCase):
    def convert(self, data):
        return macho_to_elf.write_image(*macho_to_elf.read_kernel(data))

    def test_the_kernel_is_loaded_with_its_addresses_moved(self):
        image, _ = self.convert(kernel(REBASE))
        memory, entry, note = load(image, 0x10000000)
        self.assertEqual(entry, 0x1000)
        self.assertEqual(memory[0x1000:0x1004], b"\x0f\x0b\x0f\x0b")
        self.assertEqual(
            struct.unpack_from("<3Q", memory, 0x5000), (0x10001000, 7, 0x10006000)
        )
        block = struct.pack("<3I4sQ", 4, 8, 1, b"DSX\0", 2 << 20)
        stacks = struct.pack("<3I4s5Q", 4, 40, 2, b"DSX\0", 16384, 4096, 16, 24, 1)
        branches = struct.pack("<3I4s4Q", 4, 32, 3, b"DSX\0", 0x1200, 0x2400, 0x700, 4)
        self.assertEqual(note, block + stacks + branches)
        self.assertEqual(memory[0x2400:0x4000], SETS)

    def test_a_kernel_without_the_functions_for_its_branches_is_refused(self):
        at, sets = BRANCHES
        for wrong, why in (
            ((), "no functions for its branches"),
            ((at,), "no functions for its branches"),
            ((at, (*sets[:2], 0x1500, *sets[3:])), "of another size"),
            ((at, (*sets[:3], 0x3700 - 0x1C00, 0)), "of the kind"),
        ):
            with self.assertRaisesRegex(macho_to_elf.NotAKernel, why):
                self.convert(kernel(REBASE, branches=wrong))

    def test_the_header_in_memory_names_the_addresses_it_is_at(self):
        image, _ = self.convert(kernel(REBASE))
        memory, _, _ = load(image, 0x10000000)
        text = 32
        data = text + 72 + 3 * 80
        self.assertEqual(struct.unpack_from("<Q", memory, text + 24)[0], 0x10000000)
        self.assertEqual(struct.unpack_from("<Q", memory, text + 72 + 32)[0], 0x10001000)
        self.assertEqual(struct.unpack_from("<Q", memory, data + 24)[0], 0x10004000)
        self.assertEqual(struct.unpack_from("<Q", memory, data + 72 + 80 + 32)[0], 0x10006000)

    def test_the_header_in_memory_says_how_many_pages_the_image_takes(self):
        image, moved = self.convert(kernel(REBASE))
        memory, _, _ = load(image, 0x10000000)
        # Eight pages of segments, and one of a table of `moved` relocations.
        self.assertLess(64 + 24 * moved, 0x1000)
        self.assertEqual(struct.unpack_from("<I", memory, 28)[0], 9)

    def test_code_and_read_only_data_in_one_piece_each_are_taken(self):
        self.convert(kernel(REBASE, more=[(b"__MORE_TEXT", 0x2000, 5), (b"__DATA_CONST", 0x3000, 1)]))
        # Read-only data behind the data is one piece too, when there is no other.
        self.convert(kernel(REBASE, more=[(b"__LINKINFO", 0x8000, 1)]))

    def test_what_the_linker_adds_behind_the_data_can_be_written(self):
        image, _ = self.convert(kernel(REBASE))
        memory, _, _ = load(image, 0x10000000)
        flags = {
            struct.unpack_from("<Q", image, at + 16)[0]: struct.unpack_from("<I", image, at + 4)[0]
            for at in range(64, 64 + 56 * struct.unpack_from("<H", image, 56)[0], 56)
        }
        self.assertEqual(flags[0x7000], 6)
        # The kernel reads its own header: the third segment, behind three sections and two.
        linkedit = 32 + (72 + 3 * 80) + (72 + 2 * 80)
        self.assertEqual(memory[linkedit + 8 : linkedit + 18], b"__LINKEDIT")
        self.assertEqual(struct.unpack_from("<2I", memory, linkedit + 56), (3, 3))

    def test_code_in_a_segment_that_cannot_be_run_is_refused(self):
        code = (b"__text", 0x8000, 4, 0x1000, 0x80000400)
        with self.assertRaisesRegex(macho_to_elf.NotAKernel, "__HIB,__text is code"):
            self.convert(kernel(REBASE, more=[(b"__HIB", 0x8000, 3, code)]))

    def test_code_behind_the_data_is_refused(self):
        with self.assertRaisesRegex(macho_to_elf.NotAKernel, "__DATA is between __TEXT and __KLD"):
            self.convert(kernel(REBASE, more=[(b"__KLD", 0x8000, 5)]))

    def test_read_only_data_on_both_sides_of_the_data_is_refused(self):
        with self.assertRaisesRegex(
            macho_to_elf.NotAKernel, "__DATA is between __DATA_CONST and __LINKINFO"
        ):
            self.convert(
                kernel(REBASE, more=[(b"__DATA_CONST", 0x3000, 1), (b"__LINKINFO", 0x8000, 1)])
            )

    def test_data_between_parts_of_the_code_is_refused(self):
        with self.assertRaisesRegex(macho_to_elf.NotAKernel, "__DATA_CONST is between"):
            self.convert(kernel(REBASE, more=[(b"__DATA_CONST", 0x2000, 1), (b"__MORE_TEXT", 0x3000, 5)]))

    def test_what_can_be_written_and_run_is_refused(self):
        with self.assertRaisesRegex(macho_to_elf.NotAKernel, "__HIB can be written and run"):
            self.convert(kernel(REBASE, more=[(b"__HIB", 0x3000, 7)]))

    def test_a_constant_and_what_is_written_are_in_pieces_of_their_own(self):
        def parts(begins):
            return [
                macho_to_elf.Segment("__DATA_CONST", 0x10000, 0xF000, 1, bytearray()),
                macho_to_elf.Segment("__DATA", 0x1F000, 0x5000, 3, bytearray(), begins),
            ]

        macho_to_elf.check_pieces(parts(0x20000))
        for shared in (None, 0x1F000):
            with self.assertRaisesRegex(macho_to_elf.NotAKernel, "__DATA_CONST and __DATA share"):
                macho_to_elf.check_pieces(parts(shared))

    def test_a_kernel_that_needs_another_image_is_refused(self):
        with self.assertRaises(macho_to_elf.NotAKernel):
            self.convert(kernel(REBASE, bind=8))

    def test_every_form_of_a_rebase_is_read(self):
        segments = [macho_to_elf.Segment("a", 0x1000, 0x1000, 3, bytearray(0x1000))]
        opcodes = bytes([0x11, 0x20, 0x00, 0x52, 0x41, 0x60, 0x02, 0x30, 0x08, 0x80, 0x02, 0x08, 0x51, 0x00])
        self.assertEqual(
            macho_to_elf.rebases(opcodes, segments),
            [0x1000, 0x1008, 0x1018, 0x1020, 0x1030, 0x1040, 0x1050],
        )


class Branches(unittest.TestCase):
    def test_the_two_functions_differ_in_four_bits_wherever_the_code_ends(self):
        for ends in (0x828000, 0x8FF9C0, 0x900000, 0x9FFFC0, 0x7FC040):
            for between in (0x40, 0xEDA00, 0x104000):

                def lies(begins, gap):
                    forget = ends + begins
                    return forget, forget + between + gap

                begins, gap = link.branch_room(*lies(0, 0), 0, 0)
                forget, sets = lies(begins, gap)
                self.assertEqual(forget ^ (sets + 0x104), 0x104104)
                # With the room that it has it needs no other.
                self.assertEqual(link.branch_room(forget, sets, begins, gap), (begins, gap))
        self.assertIsNone(link.branch_room(0x828000, 0x828000 + 0x104040, 0, 0))

    def test_a_branch_of_its_own_is_found_and_one_that_may_be_is_not(self):
        code = """
0000000000001000 <_vnode_get>:
    1000:      \tcallq\t*%rax
    1002:      \tcallq\t0x2000 <___x86_indirect_thunk_r11>
    1007:      \tretq
0000000000002000 <___x86_indirect_thunk_r11>:
    2000:      \tjmpq\t*%r11
0000000000003000 <_hosted_go_on>:
    3000:      \tretq
0000000000004000 <_hosted_going>:
    4000:      \tjmpq\t*0x8(%rcx)
    4003:      \tiretq
"""
        found, functions = branches.unguarded(code.splitlines(keepends=True))
        self.assertEqual(functions, 4)
        self.assertEqual(
            [name for name, _ in found], ["_vnode_get", "_vnode_get", "_hosted_going"]
        )


if __name__ == "__main__":
    unittest.main()
