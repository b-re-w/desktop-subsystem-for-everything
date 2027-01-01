# SPDX-License-Identifier: Apache-2.0
"""Makes the C side of messages of protobuf, for the guest's first process:

    c_codec.py <header to write> <definition>:<message>,<message>... ...

For each message a struct and two functions, put_<message>() and get_<message>(), and for each message
with a oneof (an envelope) the numbers of its parts. What a part is of is said by envelope_part() of the
header. Only what these definitions use is known: numbers, truth values, strings, bytes and lists of
strings. Anything else in a message that is asked for is an error.
"""

import hashlib
import pathlib
import re
import sys

HEADER = """/* Made by c_codec.py of {names}. Do not edit. */
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

/* Bytes of somebody else's: of the frame that a message was read from, or of whoever writes one. */
struct span {{
	const uint8_t *data;
	size_t length;
}};

/* The most strings that a list has here. A longer one is a message that cannot be read. */
#define LIST_MOST 64

static inline size_t put_number(uint8_t *at, uint64_t number)
{{
	size_t length = 0;

	for (; number >= 0x80; number >>= 7) {{
		at[length++] = (uint8_t)number | 0x80;
	}}
	at[length++] = (uint8_t)number;
	return length;
}}

/* Reads a number at *at, before `end`, and goes behind it. */
static inline bool get_number(const uint8_t **at, const uint8_t *end, uint64_t *number)
{{
	*number = 0;
	for (unsigned int shift = 0; shift < 64 && *at < end; shift += 7) {{
		const uint8_t byte = *(*at)++;

		*number |= (uint64_t)(byte & 0x7f) << shift;
		if (byte < 0x80) {{
			return true;
		}}
	}}
	return false;
}}

/* Reads the next field. One with bytes has them in `bytes`, and every other one its value in `number`. */
static inline bool get_field(const uint8_t **at, const uint8_t *end, uint32_t *field, uint64_t *number,
	struct span *bytes)
{{
	uint64_t key, length;

	*number = 0;
	*bytes = (struct span){{ NULL, 0 }};
	if (!get_number(at, end, &key) || key >> 3 > UINT32_MAX) {{
		return false;
	}}
	*field = (uint32_t)(key >> 3);
	switch (key & 7) {{
	case 0:
		return get_number(at, end, number);
	case 1:
	case 5:
		length = (key & 7) == 1 ? 8 : 4;
		break;
	case 2:
		if (!get_number(at, end, &length)) {{
			return false;
		}}
		break;
	default:
		return false;
	}}
	if (length > (uint64_t)(end - *at)) {{
		return false;
	}}
	*bytes = (struct span){{ *at, (size_t)length }};
	*at += length;
	return true;
}}

static inline size_t put_bytes(uint8_t *at, uint32_t field, struct span bytes)
{{
	size_t length = put_number(at, (uint64_t)field << 3 | 2);

	length += put_number(at + length, bytes.length);
	if (bytes.length != 0) {{
		memcpy(at + length, bytes.data, bytes.length);
	}}
	return length + bytes.length;
}}

/* The one part that an envelope has: which, and its bytes. */
static inline bool envelope_part(const uint8_t *at, size_t size, uint32_t *field, struct span *part)
{{
	const uint8_t *const end = at + size;
	uint64_t number;
	bool found = false;

	while (at < end) {{
		if (!get_field(&at, end, field, &number, part)) {{
			return false;
		}}
		found = part->data != NULL;
	}}
	return found;
}}
"""
NUMBERS = {"uint32": "uint32_t", "uint64": "uint64_t", "int32": "int32_t", "bool": "bool"}


def messages(text):
    """The messages of a definition: (repeated, type, name, number) of each field, and whether it is an
    envelope."""
    text = re.sub(r"//[^\n]*", "", text)
    found = {}
    for match in re.finditer(r"\bmessage\s+(\w+)\s*\{", text):
        depth, at = 1, match.end()
        while depth:
            depth += {"{": 1, "}": -1}.get(text[at], 0)
            at += 1
        body = text[match.end():at - 1]
        fields = re.findall(r"(repeated\s+)?\b([\w.]+)\s+(\w+)\s*=\s*(\d+)\s*(?:\[[^\]]*\])?;", body)
        found[match[1]] = ([(bool(r), kind, name, int(number)) for r, kind, name, number in fields],
                           bool(re.search(r"\boneof\b", body)))
    return found


def snake(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name).lower()


def envelope(prefix, fields):
    return "".join(f"#define {prefix}_{name.upper()} {number}u\n" for _, _, name, number in fields)


def message(name, fields):
    low = snake(name)
    inside, put, get = [], [], []
    for repeated, kind, field, number in fields:
        # Names that C's headers have as macros.
        field += "_" if field in ("stderr", "stdout", "stdin", "errno") else ""
        if kind in NUMBERS and not repeated:
            inside.append(f"\t{NUMBERS[kind]} {field};\n")
            # A negative number is written as one of 64 bits.
            wide = f"(uint64_t)(int64_t)m->{field}" if kind == "int32" else f"m->{field}"
            put.append(f"\tif (m->{field}) {{\n\t\tlength += put_number(at + length, {number << 3}u);\n"
                       f"\t\tlength += put_number(at + length, {wide});\n\t}}\n")
            value = "number != 0" if kind == "bool" else f"({NUMBERS[kind]})number"
            get.append(f"\t\tcase {number}:\n\t\t\tm->{field} = {value};\n\t\t\tbreak;\n")
        elif kind in ("string", "bytes") and not repeated:
            inside.append(f"\tstruct span {field};\n")
            put.append(f"\tif (m->{field}.length != 0) {{\n"
                       f"\t\tlength += put_bytes(at + length, {number}, m->{field});\n\t}}\n")
            get.append(f"\t\tcase {number}:\n\t\t\tm->{field} = bytes;\n\t\t\tbreak;\n")
        elif kind == "string":
            inside.append(f"\tstruct span {field}[LIST_MOST];\n\tsize_t {field}_count;\n")
            put.append(f"\tfor (size_t i = 0; i < m->{field}_count; i++) {{\n"
                       f"\t\tlength += put_bytes(at + length, {number}, m->{field}[i]);\n\t}}\n")
            get.append(f"\t\tcase {number}:\n\t\t\tif (m->{field}_count == LIST_MOST) {{\n"
                       f"\t\t\t\treturn false;\n\t\t\t}}\n"
                       f"\t\t\tm->{field}[m->{field}_count++] = bytes;\n\t\t\tbreak;\n")
        else:
            raise ValueError(f"{name}.{field} is of a kind that this does not make: {kind}")
    return f"""
struct {low} {{
{''.join(inside) or '	char none;' + chr(10)}}};

/* Writes the message, which takes its bytes and at most 20 more for each field. */
static inline size_t put_{low}(uint8_t *at, const struct {low} *m)
{{
	size_t length = 0;

	(void)at;
	(void)m;
{''.join(put)}	return length;
}}

static inline bool get_{low}(const uint8_t *at, size_t size, struct {low} *m)
{{
	const uint8_t *const end = at + size;
	struct span bytes;
	uint64_t number;
	uint32_t field;

	memset(m, 0, sizeof(*m));
	while (at < end) {{
		if (!get_field(&at, end, &field, &number, &bytes)) {{
			return false;
		}}
		switch (field) {{
{''.join(get)}		default:
			break;
		}}
	}}
	return true;
}}
"""


def make(wanted):
    """The header's text, for a list of (the definition's path, the names of its messages)."""
    names = " and ".join(pathlib.Path(path).name for path, _ in wanted)
    out = [HEADER.format(names=names)]
    for path, chosen in wanted:
        text = pathlib.Path(path).read_text(encoding="utf-8")
        known = messages(text)
        prefix = pathlib.Path(path).stem.upper()
        digest = schema_hash(text)
        out.append(f"\n#define {prefix}_SCHEMA_HASH {{ {', '.join(f'0x{byte:02x}' for byte in digest)} }}\n")
        for name in chosen:
            fields, is_envelope = known[name]
            out.append(envelope(prefix, fields) if is_envelope else message(name, fields))
    return "".join(out)


def schema_hash(text):
    """As dsx/protocol/schema has it: of the definition's words, without comments and how it is spaced."""
    text = re.sub(r"/\*.*?\*/|//[^\n]*", " ", text, flags=re.S)
    return hashlib.sha256(" ".join(re.findall(r'"(?:\\.|[^"])*"|[\w.]+|\S', text)).encode()).digest()


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    wanted = []
    for word in sys.argv[2:]:
        path, names = word.rsplit(":", 1)
        wanted.append((path, names.split(",")))
    pathlib.Path(sys.argv[1]).write_text(make(wanted), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
