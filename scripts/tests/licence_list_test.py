# SPDX-License-Identifier: Apache-2.0
"""The licence screen of the settings shows everything that a package of DSL, DSW or DSG has of others, and
nothing else (subsystems/dsl/host/packaging/licenses/works.toml and notices.py).

It writes the licences of each package, as licences_test.py does, and compares the list with them.
"""

import re
import unittest

import licences_test as packages
from licences_test import HOSTS, OTHERS, PACKAGING, ROOT, listing, notices

LICENSES = PACKAGING / "licenses"
PACKAGES = {**{host: "dsl" for host in HOSTS}, **{name: name[:3] for name in OTHERS}}


class Lists(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        packages.Bundles.setUpClass.__func__(cls)
        cls.lists = {name: listing.load(cls.folder / name) for name in PACKAGES}

    def works(self, package):
        return {work["id"]: work for work in self.lists[package]["works"]}

    def test_x_nfr6_every_crate_of_a_package_is_in_its_list(self):
        for package in PACKAGES:
            told = re.findall(r"^(\S+) (\d\S*): ", (self.folder / package / "crates.txt").read_text(encoding="utf-8"), re.M)
            self.assertGreater(len(told), 3, package)
            listed = {(work["name"], work["version"]) for key, work in self.works(package).items() if key.startswith("crate:")}
            self.assertEqual(set(told), listed, package)

    def test_x_nfr6_every_text_of_a_package_belongs_to_a_work_of_its_list(self):
        # LICENSE.txt is the project's own, and the texts of the crates and of Rust are compared above and below.
        own = {"NOTICE.txt", "LICENSE.txt", "crates.txt", "rust-library.html", listing.LIST, listing.TEXTS}
        for package, of in PACKAGES.items():
            here = {name for work in notices.works_here() if work["id"] in self.works(package) for name in work["text"]}
            for file in (self.folder / package).iterdir():
                if file.name in own:
                    continue
                headings = listing.sections(file.read_text(encoding="utf-8"))
                for heading in headings:
                    # libdrm and xxHash have their heading in the file of what they are built into.
                    if f"{file.name}#{heading}" not in here and heading != "libdrm":
                        self.fail(f"{package}: {file.name} has \"{heading}\", and works.toml has no work of it")
                if not headings:
                    self.assertIn(file.name, here, f"{package}: works.toml has no work with {file.name}")

    def test_x_nfr6_every_work_written_by_hand_is_in_a_package(self):
        for work in notices.works_here():
            there = [package for package in PACKAGES if work["id"] in self.works(package)]
            self.assertTrue(there, f"works.toml has {work['name']}, which no package has")
            self.assertIn(work["purpose"], listing.purposes())
            self.assertEqual("holders" in work, "holders_in" in work, f"{work['name']}: say where its holders are written")
            if "changes" in work:
                self.assertTrue((ROOT / work["changes"]).is_dir(), f"{work['name']}: there is no {work['changes']}")

    def test_x_nfr6_every_library_of_the_x_server_is_a_work(self):
        script = (ROOT / "subsystems/dsl/guest/x11/make.sh").read_text(encoding="utf-8")
        taken = re.search(r"# Whose licences x-server\.txt has.*?\n(.*?)\)\n", script, re.S)[1]
        plain = lambda name: re.sub(r"^lib|[^a-z]", "", name.lower())
        libraries = {plain(name.split(".so")[0]) for name in re.findall(r"\S+\.so\.\d+", taken)}
        self.assertGreater(len(libraries), 15)
        works = {plain(work["name"]) for work in notices.works_here()
                 if any(name.startswith("x-server.txt") for name in work["text"])}
        # A library by another name than its project's.
        other = {"bz": "bzip", "brotlidec": "brotli", "brotlicommon": "brotli", "waylandclient": "wayland", "z": "zlib"}
        libraries = {other.get(name, name) for name in libraries}
        works = {"zlib" if name in ("z", "zlib") else name for name in works}
        self.assertLessEqual(libraries, works)
        # Of the rest, the script itself says that it is there.
        self.assertEqual(works - libraries, {"xwayland", "xkbcomp", "xkeyboardconfig", "mesadril"})

    def test_x_nfr6_the_large_works_come_first_and_ours_to_them_are_named(self):
        for package, large in (("windows", {"linux", "gfxstream", "mesa", "xwayland", "winfsp", "rust-std"}),
                               ("linux", {"linux", "xwayland", "rust-std"}), ("macos", {"linux", "rust-std"}),
                               ("dsg-windows", {"xnu", "rust-std"}), ("dsw-windows", {"rust-std"})):
            works = self.works(package)
            self.assertEqual({key for key, work in works.items() if work["group"] == "foundation"}, large, package)
        windows = self.works("windows")
        for key, folder in (("linux", "dsx/kernel/linux"), ("gfxstream", "patches/gfxstream"), ("mesa", "patches/mesa")):
            self.assertTrue(windows[key]["changes"].endswith(f"/{folder}"), key)
        self.assertNotIn("changes", windows["winfsp"])

    def test_x_nfr6_what_a_copyleft_licence_asks_for_is_told(self):
        released = self.works("linux")
        self.assertIn("DSL-v0.0.1-kernel-source-arm64.tar.gz", released["linux"]["offer"])
        self.assertIn("DSL-v0.0.1-glibc-source-arm64.tar", released["glibc"]["offer"])
        self.assertIn("-L native=<folder>", released["glibc"]["offer"])
        self.assertIn("winfsp/tree/v", self.works("windows")["winfsp"]["offer"])
        self.assertIn("DSG-v0.0.1-kernel-source-x64.tar.gz", self.works("dsg-windows")["xnu"]["offer"])


if __name__ == "__main__":
    unittest.main()
