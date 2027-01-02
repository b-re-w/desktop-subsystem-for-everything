# SPDX-License-Identifier: Apache-2.0
"""The list of works that the licence screen shows (listing.py), and the words that come with it.

A test of each repository runs this and looks at what its own packages have.
"""

import gzip
import json
import string
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import listing  # noqa: E402: it is in the folder above


def work(**over):
    return {"id": "thing", "name": "thing", "licence": "MIT", "texts": [("LICENSE", "Copyright (c) 2020 Ann\n\nDo as you like.")],
            **over}


class Holders(unittest.TestCase):
    def found(self, text):
        return listing.holders_of([text])

    def test_x_nfr6_whose_a_work_is_stands_as_its_licence_says_it(self):
        for line in ("Copyright (c) 2014 The Rust Project Developers", "Copyright © 2015, Simonas Kazlauskas",
                     "(C) 1995-2022 Jean-loup Gailly and Mark Adler", "encoding_rs is copyright Mozilla Foundation.",
                     "Copyright (c) Daniel Franklin <daniel@example.invalid>",
                     "Copyrights in the `rustix` project are retained by their contributors.",
                     "libffi - Copyright (c) 1996-2025 Anthony Green, Red Hat, Inc and others."):
            self.assertEqual(self.found(f"Some Licence\n\n{line}\n\nPermission is granted."), [line])
            self.assertEqual(self.found(f"/*\n * {line}\n */"), [line])

    def test_x_nfr6_what_a_licence_says_of_copyright_itself_names_nobody(self):
        for line in ("The above copyright notice and this permission notice shall be included in",
                     "copyright notice that is included in or attached to the work", "COPYRIGHT AND PERMISSION NOTICE",
                     "AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM", "Copyright [yyyy] [name of copyright owner]",
                     "Copyright (c) <year> <copyright holders>", "(c) You must retain, in the Source form of any Derivative Works",
                     "Copyright:", "Copyright (c) 2016--2017", "software under copyright law."):
            self.assertEqual(self.found(line), [], line)
        # The GPL's own text is the Free Software Foundation's. What is under it is not.
        self.assertEqual(self.found("GNU GENERAL PUBLIC LICENSE\n\nCopyright (C) 1989 Free Software Foundation, Inc."), [])
        self.assertEqual(self.found("Copyright (C) 1991-2024 Free Software Foundation, Inc."),
                         ["Copyright (C) 1991-2024 Free Software Foundation, Inc."])

    def test_x_nfr6_a_name_on_the_next_line_belongs_to_it(self):
        self.assertEqual(self.found("Copyright 1996-2002, 2006 by\n   David Turner, and Werner Lemberg\n\nIntroduction"),
                         ["Copyright 1996-2002, 2006 by David Turner, and Werner Lemberg"])
        self.assertEqual(self.found('The library "libbzip2", and its\ndocumentation, are copyright (C) 1996-2019 Julian R Seward.  All\n'),
                         ["copyright (C) 1996-2019 Julian R Seward."])


class TheList(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def write(self, *works):
        listing.write(self.folder, "Thing", list(works))
        return listing.load(self.folder)["works"]

    def refused(self, *works):
        with self.assertRaises(listing.Wrong) as why:
            self.write(*works)
        return str(why.exception)

    def test_x_nfr6_every_text_is_there_whole_and_once(self):
        long = "Copyright © 1999 Jürgen\n" + "An unusual line.\n" * 20000 + "The end."
        works = self.write(work(texts=[("LICENSE", long), ("NOTICE", "한글 고지")]), work(id="other", texts=[("COPYING", long)]))
        first, second = works[0]["texts"], works[1]["texts"]
        self.assertEqual(listing.text_at(self.folder, first[0]).strip(), long)
        self.assertEqual(listing.text_at(self.folder, first[1]).strip(), "한글 고지")
        self.assertEqual((first[0]["at"], first[0]["size"]), (second[0]["at"], second[0]["size"]))
        # Whoever has no settings app reads them all with zcat.
        self.assertEqual(gzip.decompress((self.folder / listing.TEXTS).read_bytes()).decode(), f"{long}\n\n한글 고지\n\n")

    def test_x_nfr6_a_work_says_whose_it_is_and_what_it_does(self):
        one, = self.write(work(purpose="kernel", group="foundation", changes="https://example.invalid/patches"))
        self.assertEqual(one["holders"], ["Copyright (c) 2020 Ann"])
        self.assertEqual(one["licence_name"], "MIT License")
        self.assertEqual(set(one["purpose"]), set(listing.LANGUAGES))
        # Nobody is named where nobody is known.
        self.assertNotIn("holders", self.write(work(texts=[("LICENSE", "Do as you like.")]))[0])

    def test_x_nfr6_a_list_with_something_wrong_is_not_written(self):
        self.assertIn("text of its licence", self.refused(work(texts=[])))
        self.assertIn("is empty", self.refused(work(texts=[("LICENSE", " \n")])))
        self.assertIn("twice", self.refused(work(), work()))
        self.assertIn("no group", self.refused(work(group="friends")))
        self.assertIn("has no flying", self.refused(work(purpose="flying")))
        self.assertIn("no https address", self.refused(work(page="http://example.invalid")))
        self.assertIn("does not know", self.refused(work(licence="Unheard-of-1.0")))
        self.assertIn("not in the list", self.refused(work(of="another")))
        self.assertIn("the list has no colour", self.refused(work(colour="red")))

    def test_x_nfr6_a_copyleft_work_says_where_its_source_is(self):
        for licence in ("GPL-2.0-only", "LGPL-2.1-or-later", "MS-RL", "APSL-2.0"):
            self.assertIn("where its source is", self.refused(work(licence=licence)), licence)
            self.assertEqual(self.write(work(licence=licence, offer="beside it"))[0]["offer"], "beside it")
        # One that can be taken under another licence is.
        self.write(work(licence="MIT OR Apache-2.0 OR LGPL-2.1-or-later"))

    def test_x_nfr6_a_file_of_several_licences_is_read_by_its_headings(self):
        line = "=" * 80
        text = f"What this is.\n\n{line}\nOne\n(https://one.invalid)\n{line}\n\nthe first\n{line}\nnot a heading, as it goes on\n" \
               f"and on\n\n{line}\nTwo\n{line}\n\nthe second\n"
        found = listing.sections(text)
        self.assertEqual(list(found), ["One (https://one.invalid)", "Two"])
        self.assertIn("not a heading", found["One (https://one.invalid)"])
        self.assertEqual(found["Two"], "the second")

    def test_x_nfr6_the_notices_of_an_android_image_become_works(self):
        def xml(names, texts):
            return ("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<licenses>\n"
                    + "".join(f'<file-name contentId="{key}" lib="{lib}">{path}</file-name>\n' for key, lib, path in names)
                    + "".join(f'<file-content contentId="{key}"><![CDATA[{text}]]></file-content>\n' for key, text in texts)
                    + "</licenses>").encode()
        shared = "Copyright (C) 2010 The Android Open Source Project"
        works = listing.android_works([
            gzip.compress(xml([("a", "libone", "/system/lib64/libone.so"), ("a", "libtwo", "/system/lib64/libtwo.so"),
                               ("b", "zebra", "/system/bin/zebra")], [("a", shared), ("b", "Copyright 2001 Zoe")])),
            # Its numbers begin again, and mean other texts.
            xml([("b", "vendorlib", "/vendor/lib64/vendorlib.so")], [("b", shared)])])
        self.assertEqual([work["name"] for work in works], ["libone (+2)", "zebra"])
        self.assertEqual(works[0]["about"], "libone, libtwo, vendorlib")
        self.assertEqual(works[1]["holders"], ["Copyright 2001 Zoe"])
        listing.write(self.folder, "Android", works)
        with self.assertRaises(listing.Wrong):
            listing.android_works([xml([("a", "lost", "/system/lost")], [])])

    def test_x_nfr6_the_notices_of_rusts_library_are_read(self):
        page = ("<style>b{}</style><h1>Copyright notices</h1><p>Kept by their contributors.</p>"
                "<p><b>License:</b> Apache-2.0 OR MIT</p>\n<p><b>Copyright:</b> The Rust Project Developers</p>\n"
                "<h3>📦 thing-1.2.0+x</h3><p><b>URL:</b> <a>https://crates.io/crates/thing</a></p>"
                "<p><b>Authors:</b> Ann &lt;ann@example.invalid&gt;</p><p><b>License:</b> MIT/Apache-2.0</p><p><b>Notices:</b>"
                "<details><summary><code>LICENSE</code></summary><pre>\nDo &#34;as&#34; you like.\n</pre></details></p>"
                "<h3>📦 bare-0.1.0</h3><p><b>URL:</b> x</p><p><b>Authors:</b> </p><p><b>License:</b> MIT</p>")
        own, thing, bare = listing.rust_works(page, [("MIT.txt", "the MIT licence")], "rust")
        self.assertEqual(own["holders"], ["The Rust Project Developers"])
        self.assertIn("Kept by their contributors.", own["texts"][0][1])
        self.assertEqual((thing["name"], thing["version"], thing["licence"]), ("thing", "1.2.0+x", "MIT OR Apache-2.0"))
        self.assertEqual(thing["texts"], [("LICENSE", "Do \"as\" you like.")])
        self.assertEqual(thing["holders"], ["Ann <ann@example.invalid>"])
        self.assertIsNone(bare["holders"])
        self.assertEqual(len(self.write(own, thing, bare)), 3)
        with self.assertRaises(listing.Wrong):
            listing.rust_works("<h1>Another page</h1>", [], "rust")


class Words(unittest.TestCase):
    """The words of the screen and the purposes, in each language of the settings."""

    def test_x_nfr6_the_screen_speaks_every_language(self):
        tables = {file.stem: json.loads(file.read_text(encoding="utf-8")) for file in (HERE.parent / "texts").glob("*.json")}
        self.assertEqual(set(tables), set(listing.LANGUAGES))
        for language, table in tables.items():
            self.assertEqual(list(table), list(tables["en"]), language)
            for key, text in table.items():
                places = [field for _, field, _, _ in string.Formatter().parse(text) if field is not None]
                wanted = [field for _, field, _, _ in string.Formatter().parse(tables["en"][key]) if field is not None]
                self.assertTrue(text.strip(), f"{language}: {key}")
                self.assertEqual(places, wanted, f"{language}: {key}")
                self.assertNotIn(chr(0x2014), text, f"{language}: {key}")

    def test_x_nfr6_every_purpose_is_told_in_every_language(self):
        for key, told in listing.purposes().items():
            self.assertEqual(list(told), list(listing.LANGUAGES), key)
            for language, text in told.items():
                self.assertTrue(text.strip() and not text.endswith((".", "。")), f"{key} in {language}: {text}")
                self.assertNotIn(chr(0x2014), text, f"{key} in {language}")


if __name__ == "__main__":
    unittest.main()
