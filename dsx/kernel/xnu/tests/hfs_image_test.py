# SPDX-License-Identifier: Apache-2.0
"""Reads what tools/hfs_image.py writes as a kernel does, from the volume's header on."""

import os
import pathlib
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "tools"))
import hfs_image  # noqa: E402


class Reader:
    def __init__(self, image):
        self.data = image
        self.header = image[1024:1536]
        (self.blocks, self.free) = struct.unpack_from(">II", self.header, 44)
        self.bitmap, _, self.catalog, *_ = (self.fork(self.header, 112 + 80 * i) for i in range(5))

    def fork(self, record, at):
        size, _, blocks = struct.unpack_from(">QII", record, at)
        data = b""
        for i in range(8):
            start, count = struct.unpack_from(">II", record, at + 16 + 8 * i)
            data += self.data[start * 4096:(start + count) * 4096]
        assert len(data) == blocks * 4096
        return data[:size]

    def node(self, number):
        size = struct.unpack_from(">H", self.catalog, 14 + 18)[0]
        node = self.catalog[number * size:(number + 1) * size]
        count = struct.unpack_from(">H", node, 10)[0]
        ends = struct.unpack_from(f">{count + 1}H", node, size - 2 * count - 2)[::-1]
        return node, [node[a:b] for a, b in zip(ends, ends[1:])]

    @staticmethod
    def split(record):
        length, parent, count = struct.unpack_from(">HIH", record)
        assert length == 6 + 2 * count
        return (parent, record[8:8 + 2 * count].decode("utf-16-be")), record[2 + length:]

    def leaves(self):
        number = struct.unpack_from(">I", self.catalog, 14 + 10)[0]
        while number:
            node, records = self.node(number)
            yield from map(self.split, records)
            number = struct.unpack_from(">I", node)[0]

    def find(self, parent, name):
        """From the root of the tree down, as the kernel looks for a name."""
        number, wanted = struct.unpack_from(">I", self.catalog, 14 + 2)[0], (parent, name.lower())
        while True:
            node, records = self.node(number)
            found = None
            for k, value in map(self.split, records):
                if (k[0], k[1].lower()) <= wanted:
                    found = k, value
            if node[8] == 0xFF:
                return found[1] if (found[0][0], found[0][1].lower()) == wanted else None
            number = struct.unpack(">I", found[1])[0]

    def path(self, path):
        parent, record = 2, None
        for name in path.split("/"):
            record = self.find(parent, name)
            parent = struct.unpack_from(">I", record, 8)[0]
        return record


class Image(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = pathlib.Path(folder.name)
        self.root = self.folder / "root"
        self.root.mkdir(mode=0o755)

    def read(self, journal=8 << 20, **how):
        volume = hfs_image.Volume("DSG", 1767225600, journal)
        volume.take(self.root)
        size, used = volume.write(self.folder / "image", **how)
        data = (self.folder / "image").read_bytes()
        self.assertEqual(len(data), size)
        reader = Reader(data)
        self.assertEqual(reader.header, data[-1024:-512])
        # What is free is what the bitmap says, and the last block has the copy of the header.
        taken = sum(bin(byte).count("1") for byte in reader.bitmap)
        self.assertEqual(taken, reader.blocks - reader.free)
        self.assertEqual(taken, used // 4096 + 1)
        return reader

    def test_every_name_is_found_from_the_root_of_the_tree(self):
        for i in range(700):
            (self.root / f"{'Ab'[i % 2]}-name-{i:04}").write_bytes(b"%d" % i * i)
        reader = self.read()
        for i in range(700):
            record = reader.find(2, f"{'aB'[i % 2]}-NAME-{i:04}")
            self.assertEqual(reader.fork(record, 88), b"%d" % i * i)
        keys = [(parent, name.lower()) for (parent, name), _ in reader.leaves()]
        self.assertEqual(keys, sorted(set(keys)))

    def test_folders_modes_and_links(self):
        (self.root / "usr/lib").mkdir(parents=True)
        (self.root / "usr/lib/dyld").write_bytes(b"x" * 5000)
        os.chmod(self.root / "usr/lib/dyld", 0o755)
        os.symlink("usr/lib/dyld", self.root / "link")
        reader = self.read()
        record = reader.path("usr/lib/dyld")
        self.assertEqual(reader.fork(record, 88), b"x" * 5000)
        self.assertEqual(struct.unpack_from(">H", record, 42)[0], 0o100755)
        record = reader.path("link")
        self.assertEqual(struct.unpack_from(">H", record, 42)[0], 0o120755)
        self.assertEqual(reader.fork(record, 88), b"usr/lib/dyld")
        self.assertEqual(record[48:56], b"slnkrhap")
        # usr, link and the journal's two.
        self.assertEqual(struct.unpack_from(">I", reader.find(1, "DSG"), 4)[0], 4)
        self.assertEqual(struct.unpack_from(">I", reader.path("usr"), 4)[0], 1)

    def test_the_kernel_is_told_to_make_the_journal(self):
        reader = self.read()
        block = struct.unpack_from(">I", reader.header, 12)[0] * 4096
        flags, offset, size = struct.unpack_from(">I32xQQ", reader.data, block)
        self.assertEqual((flags, size), (5, 8 << 20))
        self.assertEqual(offset // 4096, struct.unpack_from(">I", reader.path(".journal"), 88 + 16)[0])

    def test_one_to_be_read_has_no_journal_and_little_to_spare(self):
        (self.root / "a").write_bytes(b"a" * (1 << 20))
        reader = self.read(journal=0)
        self.assertEqual(struct.unpack_from(">I", reader.header, 12)[0], 0)
        self.assertFalse(struct.unpack_from(">I", reader.header, 4)[0] & 0x2000)
        self.assertIsNone(reader.find(2, ".journal"))
        self.assertLess(reader.free, 100)

    def test_what_it_cannot_write_is_refused(self):
        with self.assertRaises(ValueError):
            self.read(size=1 << 20)
        (self.root / "\u00e9").write_bytes(b"")
        with self.assertRaises(ValueError):
            self.read()


if __name__ == "__main__":
    unittest.main()
