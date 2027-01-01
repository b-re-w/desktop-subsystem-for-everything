# SPDX-License-Identifier: Apache-2.0
"""Writes a folder as an HFS Plus volume, which XNU mounts as its root.

    hfs_image.py <folder> <image> [--size <MiB>] [--name <name>] [--date <seconds since 1970>]
                 [--read-only]

Everything belongs to root, with the modes that the files have here. The volume has a journal, which
the kernel writes the first time that it mounts it, and the image has holes where nothing is. Without
--size it is a quarter larger than what is in it, with 32 MiB to spare. One that is only ever read
(--read-only) has neither a journal nor anything to spare.

The format is that of Apple's Technical Note TN1150 and of hfs_format.h in Apple's published hfs.
Names are of ASCII alone: those of others would have to be taken apart as Unicode's tables of 1998 do.
"""

import argparse
import os
import pathlib
import stat
import struct

BLOCK = 4096
NODE = 8192
# Seconds between the beginning of 1904, which HFS counts from, and that of 1970.
SINCE_1904 = 2082844800
MIB = 1 << 20

ROOT_PARENT, ROOT, EXTENTS, CATALOG, ALLOCATION, ATTRIBUTES, FIRST_USER = 1, 2, 3, 4, 6, 8, 16
FOLDER, FILE, FOLDER_THREAD, FILE_THREAD = 1, 2, 3, 4
LEAF, INDEX, HEADER = -1, 0, 1
BIG_KEYS, VARIABLE_INDEX_KEYS = 2, 4
# Cleanly unmounted, and with zeros in the nodes that are not used.
VOLUME, JOURNALED = 0x100 | 0x80000000, 0x2000
THREAD_EXISTS = 2
JOURNAL_INSIDE, JOURNAL_TO_BE_MADE = 1, 4


def fork(size=0, start=0, clump=0):
    blocks = blocks_of(size)
    return struct.pack(">QII16I", size, clump, blocks, *((start, blocks) if blocks else (0, 0)), *[0] * 14)


def blocks_of(size):
    return -(-size // BLOCK)


def spelled(name):
    """A name as the volume has it: the characters that may not be in one change places."""
    if not name.isascii() or not 0 < len(name) < 256:
        raise ValueError(f"a name that this does not write: {name!r}")
    return name.replace(":", "/")


def key(parent, name=""):
    text = name.encode("utf-16-be")
    return struct.pack(">HIH", 6 + len(text), parent, len(name)) + text


def order(parent, name):
    """The kernel compares names without their case, and by the number of each character."""
    return parent, name.lower()


class Tree:
    """A B-tree with all of its records, which come in order."""

    def __init__(self, records, node, longest, attributes, spare):
        self.node, self.longest, self.attributes = node, longest, attributes
        self.count = len(records)
        self.nodes = [b""]
        level, height, self.first, self.last = records, 1, 0, 0
        while level:
            made = self.level(level, LEAF if height == 1 else INDEX, height)
            if height == 1:
                self.first, self.last = made[0][1], made[-1][1]
            self.root, self.depth = made[0][1], height
            level = [(k, struct.pack(">I", number)) for k, number in made] if len(made) > 1 else []
            height += 1
        if not records:
            self.root = self.depth = 0
        blocks = blocks_of(max(len(self.nodes) * node * 2, spare))
        self.size = blocks * BLOCK
        self.total = self.size // node
        if self.total > (node - 256) * 8:
            raise ValueError("more nodes than the first one of a tree has bits for")

    def level(self, records, kind, height):
        """Fills nodes, and returns the first key of each and its number."""
        groups, room = [[]], self.node - 14 - 2
        for k, value in records:
            size = len(k) + len(value) + 2
            if size > room:
                groups.append([])
                room = self.node - 14 - 2
            groups[-1].append((k, value))
            room -= size
        at = len(self.nodes)
        for i, group in enumerate(groups):
            forward = at + i + 1 if i + 1 < len(groups) else 0
            backward = at + i - 1 if i else 0
            self.nodes.append(self.pack(kind, height, forward, backward, [k + v for k, v in group]))
        return [(group[0][0], at + i) for i, group in enumerate(groups)]

    def pack(self, kind, height, forward, backward, records):
        data = bytearray(struct.pack(">IIbBHH", forward, backward, kind, height, len(records), 0))
        ends = []
        for record in records:
            ends.append(len(data))
            data += record
        ends.append(len(data))
        ends = struct.pack(f">{len(ends)}H", *reversed(ends))
        return bytes(data) + bytes(self.node - len(data) - len(ends)) + ends

    def bytes(self):
        used = len(self.nodes)
        head = struct.pack(">HIIIIHHIIHIBBI64x", self.depth, self.root, self.count, self.first, self.last,
                           self.node, self.longest, self.total, self.total - used, 0, self.size, 0, 0,
                           self.attributes)
        bits = bits_set(used).ljust(self.node - 256, b"\0")
        self.nodes[0] = self.pack(HEADER, 0, 0, 0, [head, bytes(128), bits])
        return b"".join(self.nodes)


def bits_set(count):
    """`count` bits that are set, from the highest of the first byte on."""
    whole, rest = divmod(count, 8)
    return b"\xff" * whole + (bytes([0xFF << (8 - rest) & 0xFF]) if rest else b"")


class Volume:
    def __init__(self, name, date, journal=8 * MIB):
        self.date = date + SINCE_1904
        self.journal = journal
        self.records = []
        self.next = FIRST_USER
        self.files = self.folders = 0
        # What the image has beside its records: (size, where it is from), in the order of its blocks.
        self.contents = []
        self.data = 0
        self.name = spelled(name)

    def add(self, parent, name, record):
        self.records.append((order(parent, name), key(parent, name), record))

    def owner(self, mode):
        return struct.pack(">IIBBHI", 0, 0, 0, 0, mode, 1)

    def times(self):
        return struct.pack(">5I", *[self.date] * 4, 0)

    def thread(self, kind, number, parent, name):
        text = name.encode("utf-16-be")
        self.add(number, "", struct.pack(">hhIH", kind, 0, parent, len(name)) + text)

    def file(self, parent, name, mode, size, source, finder=b""):
        """A file whose bytes are `source`, or those of the file at that path. Returns where they begin,
        counted from the first block of contents."""
        number, self.next = self.next, self.next + 1
        at = self.data
        self.contents.append((size, source))
        self.data += blocks_of(size)
        self.files += 1
        self.add(parent, name, (number, mode, size, at, finder))
        self.thread(FILE_THREAD, number, parent, name)
        return at

    def folder(self, parent, name, mode, number=None):
        if number is None:
            number, self.next = self.next, self.next + 1
            self.folders += 1
        place = len(self.records)
        self.add(parent, name, None)
        self.thread(FOLDER_THREAD, number, parent, name)
        return number, place, mode

    def folder_ends(self, folder, items):
        number, place, mode = folder
        record = struct.pack(">hHII", FOLDER, 0, items, number) + self.times() + self.owner(mode) + bytes(40)
        self.records[place] = (*self.records[place][:2], record)

    def take(self, path, parent=ROOT_PARENT, name=None, number=ROOT):
        """Everything in the folder `path`."""
        root = name is None
        own = self.folder(parent, self.name if root else name, path.stat().st_mode, number)
        items = 0
        if root and self.journal:
            # The journal, and the block that says where it is, are files that nobody is shown.
            hidden = struct.pack(">IIH", 0, 0, 0x5000)
            self.info = self.file(ROOT, ".journal_info_block", stat.S_IFREG, BLOCK, None, hidden)
            self.log = self.file(ROOT, ".journal", stat.S_IFREG, self.journal, None, hidden)
            items = 2
        folded = set()
        for entry in sorted(os.scandir(path), key=lambda e: e.name):
            name = spelled(entry.name)
            if name.lower() in folded:
                raise ValueError(f"two names differ only in case: {entry.path}")
            folded.add(name.lower())
            items += 1
            mode = entry.stat(follow_symlinks=False).st_mode
            if stat.S_ISLNK(mode):
                target = os.readlink(entry.path).encode()
                self.file(own[0], name, stat.S_IFLNK | 0o755, len(target), target, b"slnkrhap")
            elif stat.S_ISDIR(mode):
                self.take(pathlib.Path(entry.path), own[0], name, None)
            elif stat.S_ISREG(mode):
                self.file(own[0], name, mode, entry.stat().st_size, pathlib.Path(entry.path))
            else:
                raise ValueError(f"neither a file, a folder nor a link: {entry.path}")
        self.folder_ends(own, items)

    def file_record(self, first, value):
        number, mode, size, at, finder = value
        return (struct.pack(">hHII", FILE, THREAD_EXISTS, 0, number) + self.times() + self.owner(mode)
                + finder.ljust(32, b"\0") + bytes(8) + fork(size, first + at if size else 0) + fork())

    def write(self, image, size=None):
        self.records.sort(key=lambda record: record[0])

        def catalog(first):
            return Tree([(k, v if isinstance(v, bytes) else self.file_record(first, v))
                         for _, k, v in self.records], NODE, 516, BIG_KEYS | VARIABLE_INDEX_KEYS, 4 * MIB)

        # How long the trees are does not depend on where things are.
        trees = [Tree([], BLOCK, 10, BIG_KEYS, MIB), catalog(0),
                 Tree([], NODE, 266, BIG_KEYS | VARIABLE_INDEX_KEYS, MIB)]
        needed = sum(tree.size for tree in trees) + self.data * BLOCK
        if size is None:
            size = needed * 5 // 4 + 32 * MIB if self.journal else needed + needed // 16384 + 64 * BLOCK
        total = size // BLOCK
        bitmap = blocks_of(-(-total // 8)) * BLOCK
        starts = []
        # The first block has the volume's header in it, and the last one the copy.
        at = 1
        for length in (bitmap, *(tree.size for tree in trees)):
            starts.append(at)
            at += length // BLOCK
        first = at
        used = first + self.data
        if used + 1 > total:
            raise ValueError(f"{size // MIB} MiB is too little: {used // 256 + 1} MiB are used")
        trees[1] = catalog(first)

        header = struct.pack(
            ">HHI4sI4I2I3I4IIQ32x", 0x482B, 4, VOLUME | (JOURNALED if self.journal else 0),
            b"HFSJ" if self.journal else b"10.0", first + self.info if self.journal else 0,
            self.date, self.date, 0, self.date, self.files, self.folders,
            BLOCK, total, total - used - 1, used, 65536, 65536, self.next, 1, 1)
        header += fork(bitmap, starts[0], bitmap)
        for tree, start in zip(trees, starts[1:]):
            header += fork(tree.size, start, tree.size)
        header += fork()
        assert len(header) == 512

        with open(image, "wb") as out:
            out.truncate(total * BLOCK)
            out.seek(1024)
            out.write(header)
            out.seek(total * BLOCK - 1024)
            out.write(header)
            out.seek(starts[0] * BLOCK)
            out.write(bits_set(used))
            out.seek(starts[0] * BLOCK + (total - 1) // 8)
            last = 0x80 >> (total - 1) % 8
            if (total - 1) // 8 == used // 8:
                last |= bits_set(used % 8)[0] if used % 8 else 0
            out.write(bytes([last]))
            for tree, start in zip(trees, starts[1:]):
                out.seek(start * BLOCK)
                out.write(tree.bytes())
            at = first
            for length, source in self.contents:
                if source is not None:
                    data = source if isinstance(source, bytes) else source.read_bytes()
                    if len(data) != length:
                        raise ValueError(f"{source} changed meanwhile")
                    out.seek(at * BLOCK)
                    out.write(data)
                at += blocks_of(length)
            if self.journal:
                out.seek((first + self.info) * BLOCK)
                out.write(struct.pack(">I32xQQ", JOURNAL_INSIDE | JOURNAL_TO_BE_MADE,
                                      (first + self.log) * BLOCK, self.journal))
        return total * BLOCK, used * BLOCK


def main():
    words = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    words.add_argument("folder", type=pathlib.Path)
    words.add_argument("image", type=pathlib.Path)
    words.add_argument("--size", type=int, help="of the volume, in MiB")
    words.add_argument("--name", default="DSG")
    words.add_argument("--read-only", action="store_true")
    words.add_argument("--date", type=int, default=int(os.environ.get("SOURCE_DATE_EPOCH", 1767225600)))
    words = words.parse_args()
    volume = Volume(words.name, words.date, 0 if words.read_only else 8 * MIB)
    volume.take(words.folder)
    size, used = volume.write(words.image, words.size and words.size * MIB)
    print(f"{words.image}: {size // MIB} MiB, {used // MIB} MiB of them used, "
          f"{volume.files} files and {volume.folders} folders")


if __name__ == "__main__":
    main()
