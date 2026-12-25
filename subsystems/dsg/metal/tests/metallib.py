"""Packs LLVM bitcode into a Metal library, so that the tests need no file of Apple's compiler.

    metallib.py <out.metallib> <kind>:<function>:<bitcode file> ...

`kind` is vertex, fragment or kernel. Every function has a module of its own, as Apple's linker
leaves them.

The layout (all numbers little endian), as far as it is needed to be read back:

    header, 88 bytes
        "MTLB", then the target platform, the versions of the format and the file's kind
        the size of the file
        offset and size of: the function list, the public metadata, the private metadata, the bitcode
    function list
        the number of functions, then for each one
            the size of its description, which counts itself
            tags: four letters, a 16 bit size and that many bytes
                NAME  the name, ended by a zero byte
                TYPE  one byte, 0 vertex, 1 fragment, 2 kernel
                MDSZ  the size of its bitcode
                OFFT  its offsets in the public metadata, the private metadata and the bitcode
            "ENDT", which has no size
    public and private metadata, one empty list for each function here
    bitcode

What reads them is the only judge of these files: a library of Apple's compiler has more in it than
this, and nothing here shows that such a library is read well.
"""

import struct
import sys

KINDS = {"vertex": 0, "fragment": 1, "kernel": 2}
HEADER = struct.Struct("<4sHHHBBHH QQQQQQQQQ")


def tag(name: bytes, value: bytes) -> bytes:
    return name + struct.pack("<H", len(value)) + value


def pack(functions: list[tuple[int, str, bytes]]) -> bytes:
    descriptions = b""
    metadata = b""
    bitcode = b""
    for kind, name, module in functions:
        tags = (
            tag(b"NAME", name.encode() + b"\0")
            + tag(b"TYPE", bytes([kind]))
            + tag(b"MDSZ", struct.pack("<Q", len(module)))
            + tag(b"OFFT", struct.pack("<QQQ", len(metadata), len(metadata), len(bitcode)))
            + b"ENDT"
        )
        descriptions += struct.pack("<I", len(tags) + 4) + tags
        metadata += struct.pack("<I", 4) + b"ENDT"
        bitcode += module
    listing = struct.pack("<I", len(functions)) + descriptions

    sections = []
    at = HEADER.size
    for section in (listing, metadata, metadata, bitcode):
        sections += [at, len(section)]
        at += len(section)
    header = HEADER.pack(b"MTLB", 0x8001, 1, 2, 0, 0x81, 14, 0, at, *sections)
    return header + listing + metadata + metadata + bitcode


def main() -> None:
    out, *entries = sys.argv[1:]
    functions = []
    for entry in entries:
        kind, name, path = entry.split(":", 2)
        with open(path, "rb") as file:
            functions.append((KINDS[kind], name, file.read()))
    with open(out, "wb") as file:
        file.write(pack(functions))


if __name__ == "__main__":
    main()
