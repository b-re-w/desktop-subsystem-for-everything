# SPDX-License-Identifier: Apache-2.0
"""Compiles what c_codec.py makes, and has it read and write the bytes of the Rust side's test."""

import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))
import c_codec  # noqa: E402

# x_fr28_a_message_has_the_bytes_that_the_guests_side_reads has the same.
FRAME = "521808ac0212026c7312022d6c1818205028013205787465726d"
PROGRAM = r"""
#include <assert.h>
#include <stdio.h>
#include "protocol.h"

int main(void)
{
	static const uint8_t frame[] = { FRAME };
	struct open_shell asked;
	struct shell_exited exited = { .exit_code = -1 }, again;
	struct span part;
	uint8_t bytes[256];
	uint32_t which;
	size_t length;

	assert(envelope_part(frame, sizeof(frame), &which, &part) && which == GUEST_OPEN_SHELL);
	assert(get_open_shell(part.data, part.length, &asked));
	assert(asked.shell == 300 && asked.command_count == 2 && asked.rows == 24 && asked.cols == 80 && asked.pty);
	assert(asked.command[1].length == 2 && !memcmp(asked.command[1].data, "-l", 2));
	assert(asked.terminal.length == 5 && !memcmp(asked.terminal.data, "xterm", 5));
	length = put_open_shell(bytes, &asked);
	assert(length == part.length && !memcmp(bytes, part.data, length));
	for (size_t cut = 0; cut < sizeof(frame); cut++) {
		assert(!envelope_part(frame, cut, &which, &part));
	}
	length = put_shell_exited(bytes, &exited);
	assert(length == 11 && get_shell_exited(bytes, length, &again) && again.exit_code == -1);
	return 0;
}
"""


class Codec(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = pathlib.Path(folder.name)

    @unittest.skipUnless(shutil.which("cc"), "there is no C compiler")
    def test_x_fr28_the_guests_side_reads_and_writes_what_the_hosts_does(self):
        api = HERE.parent.parent.parent / "dsx/protocol/host_api.proto"
        text = c_codec.make([(HERE / "guest.proto", ["Envelope", "Hello", "OpenShell"]),
                             (api, ["Envelope", "ShellExited"])])
        (self.folder / "protocol.h").write_text(text)
        frame = ", ".join(f"0x{byte:02x}" for byte in bytes.fromhex(FRAME))
        (self.folder / "test.c").write_text(PROGRAM.replace("FRAME", frame))
        subprocess.run(["cc", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-fsanitize=undefined",
                        "-o", "test", "test.c"], cwd=self.folder, check=True)
        subprocess.run(["./test"], cwd=self.folder, check=True)

    def test_what_it_does_not_know_is_refused(self):
        definition = self.folder / "a.proto"
        definition.write_text("message A { repeated uint32 x = 1; }")
        with self.assertRaises(ValueError):
            c_codec.make([(definition, ["A"])])

    def test_the_hash_is_of_the_words_alone(self):
        one = c_codec.schema_hash("message A { // x\n  string b = 1; }")
        self.assertEqual(one, c_codec.schema_hash("message A{string b=1;}"))
        self.assertNotEqual(one, c_codec.schema_hash("message A{string b=2;}"))


if __name__ == "__main__":
    unittest.main()
