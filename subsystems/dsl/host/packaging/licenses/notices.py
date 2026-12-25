#!/usr/bin/env python3
"""Writes the licences of what an installed DSL is made of into a folder.

    notices.py <folder> --host <target> --guest <target> [--windows] [--glibc <folder>]

    NOTICE.txt      what is in it, who made it and where its source is
    LICENSE.txt     DSL's own licence
    gpl-2.0.txt     the licence of the kernel
    crates.txt      every Rust crate in the programs of the host and the guest, with the texts its
                    maker ships with it
    guest-libraries.txt
                    the licences of the C libraries in the guest's first files
    wix-ms-rl.txt   with --windows: the licence of the engine of setup.exe
    lgpl-2.1.txt, glibc.txt
                    on Linux: the licence of the C library inside dsl-process, and that library's
                    own notices, from the folder build-guest-process.sh writes (--glibc)

The crates are the ones Cargo resolves for the programs that are installed, for the two targets.
One that names no licence fails the package.
"""

import argparse
import json
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
REPOSITORY = "https://github.com/thisisthepy/desktop-subsystem-for-everything"
# The packages whose programs are installed, by the workspace they are in and where they run.
PROGRAMS = {
    "dsx": {"host": ["dsx-process"], "guest": []},
    "subsystems/dsl": {
        "host": ["dsl-host-core", "dsl-host-cuda", "dsl-host-kernel"],
        "guest": ["dsl-init", "dsl-integration", "dsl-compositor", "dsl-guest-cuda", "dsl-guest-nvml"],
    },
}
TEXTS = ("licen", "copying", "notice", "unlicense", "copyright")


def metadata(workspace: Path, target: str) -> dict:
    told = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target,
         "--manifest-path", str(workspace / "Cargo.toml")],
        check=True, stdout=subprocess.PIPE, encoding="utf-8")
    return json.loads(told.stdout)


def crates_of(told: dict, programs: list) -> list:
    """The crates from outside this repository that are built into the packages `programs`."""
    packages = {package["id"]: package for package in told["packages"]}
    names = {package["name"]: package["id"] for package in told["packages"] if package["source"] is None}
    missing = [name for name in programs if name not in names]
    if missing:
        sys.exit(f"notices.py: the workspace has no package {', '.join(missing)}")
    needs = {node["id"]: node["deps"] for node in told["resolve"]["nodes"]}
    seen, left = set(), [names[name] for name in programs]
    while left:
        one = left.pop()
        if one in seen:
            continue
        seen.add(one)
        left += [need["pkg"] for need in needs[one]
                 if any(kind["kind"] is None for kind in need["dep_kinds"])]
    return [packages[one] for one in seen if packages[one]["source"] is not None]


def crates_text(crates: list) -> str:
    texts, lines = {}, []
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        if not crate["license"] and not crate["license_file"]:
            sys.exit(f"notices.py: {name} names no licence")
        lines.append(f"{name}: {crate['license'] or 'its own licence'} ({crate['repository'] or 'crates.io'})")
        for file in sorted(Path(crate["manifest_path"]).parent.iterdir()):
            if file.is_file() and file.name.lower().startswith(TEXTS):
                text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
                texts.setdefault(text, []).append(name)
    lines.append("")
    for text, of in texts.items():
        lines += ["=" * 80, ", ".join(sorted(set(of))), "=" * 80, "", text, ""]
    return "\n".join(lines)


def glibc_notice(source: str, target: str, commit: str) -> list:
    """What the LGPL 2.1 asks of a program that has the library inside it (section 6): that it says
    so, has the licence with it, and that whoever has the program can link it with a changed
    library. The sources of both are offered where the package is (6d)."""
    name, version = source.split()
    return [
        "",
        "The GNU C Library (glibc), inside dsl-process",
        "    The program dsl-process uses the GNU C Library and has it inside it. The library is",
        "    under the GNU Lesser General Public License, version 2.1 or later (lgpl-2.1.txt); its",
        "    own notices are in glibc.txt.",
        f"    It is Ubuntu's, unchanged, made from the source package {name} {version}. That",
        "    source is offered beside this package, where this package is downloaded from.",
        "    You may change the library, link dsl-process with it again, and reverse engineer",
        "    dsl-process to debug such changes. The source of dsl-process is",
        f"    {REPOSITORY}",
        f"    at commit {commit}.",
        "    In its folder subsystems/dsl this links it with the libc.a in a folder of yours:",
        f"        DSL_VERSION=<version> cargo rustc --release --target {target} \\",
        "            -p dsl-host-kernel --bin dsl-process -- \\",
        "            -C target-feature=+crt-static -L native=<folder>",
        "    The program goes to /usr/lib/dsl/bin/dsl-process.",
    ]


def notice(windows: bool, glibc: str, target: str) -> str:
    revision = next(line for line in (ROOT / "dsx/kernel/linux/revision").read_text(encoding="utf-8").splitlines()
                    if line and not line.startswith("#"))
    commit = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], check=True,
                            stdout=subprocess.PIPE, encoding="utf-8").stdout.strip()
    parts = [
        "Desktop Subsystem for Linux",
        "Copyright ThisIsThePy. Licensed under the Apache License 2.0 (LICENSE.txt).",
        "",
        "An independent open source project, not affiliated with or endorsed by Microsoft or",
        "Canonical. Linux is a registered trademark of Linus Torvalds. Ubuntu is a registered",
        "trademark of Canonical Ltd.",
        "",
        "No distribution is part of this installation: each is downloaded from its publisher when",
        "the user installs it, and has its own licences inside.",
        "",
        "The guest kernel (vmlinux)",
        "    Linux, under the GNU General Public License, version 2 only (gpl-2.0.txt).",
        "    Its source is Android's common kernel,",
        "    https://android.googlesource.com/kernel/common, at commit",
        f"    {revision},",
        "    with what DSL adds to it and builds it with, in dsx/kernel/linux and",
        "    subsystems/dsl/kernel of",
        f"    {REPOSITORY}",
        f"    at commit {commit}.",
        "",
        "Rust crates in DSL's programs",
        "    crates.txt lists them, with their licences.",
        "",
        "musl and libxkbcommon, in the guest's first files",
        "    guest-libraries.txt has their licences.",
    ]
    if glibc:
        parts += glibc_notice(glibc, target, commit)
    if windows:
        parts += [
            "",
            "WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos",
            "    https://github.com/winfsp/winfsp",
            "    Setup installs its official package, unchanged, beside DSL. It has its own licence,",
            "    the GNU General Public License, version 3, with an exception for free software.",
            "",
            "WiX Toolset (the engine of setup.exe), Copyright (c) .NET Foundation and contributors",
            "    https://github.com/wixtoolset/wix, under the Microsoft Reciprocal License",
            "    (wix-ms-rl.txt).",
        ]
    return "\n".join(parts) + "\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("--host", required=True, help="the target of the host's programs")
    parser.add_argument("--guest", required=True, help="the target of the guest's programs")
    parser.add_argument("--windows", action="store_true", help="also what only setup.exe has")
    parser.add_argument("--glibc", type=Path, help="what build-guest-process.sh says of the C library")
    options = parser.parse_args()
    if ("linux" in options.host) != (options.glibc is not None):
        sys.exit("notices.py: --glibc is for the packages of Linux, where dsl-process has glibc inside it")
    glibc = (options.glibc / "source").read_text(encoding="utf-8").strip() if options.glibc else ""
    if options.glibc and len(glibc.split()) != 2:
        sys.exit(f"notices.py: {options.glibc / 'source'} names no source package and version")
    crates = {}
    for workspace, programs in PROGRAMS.items():
        for side, target in (("host", options.host), ("guest", options.guest)):
            if programs[side]:
                for crate in crates_of(metadata(ROOT / workspace, target), programs[side]):
                    crates[(crate["name"], crate["version"])] = crate
    options.folder.mkdir(parents=True, exist_ok=True)

    def write(name: str, text: str):
        (options.folder / name).write_text(text, encoding="utf-8", newline="\n")

    write("NOTICE.txt", notice(options.windows, glibc, options.host))
    write("crates.txt", crates_text([crates[key] for key in sorted(crates)]))
    shutil.copyfile(ROOT / "LICENSE", options.folder / "LICENSE.txt")
    for text in ("gpl-2.0.txt", "guest-libraries.txt"):
        shutil.copyfile(HERE / text, options.folder / text)
    if options.glibc:
        shutil.copyfile(HERE / "lgpl-2.1.txt", options.folder / "lgpl-2.1.txt")
        shutil.copyfile(options.glibc / "copyright", options.folder / "glibc.txt")
    if options.windows:
        shutil.copyfile(HERE / "wix-ms-rl.txt", options.folder / "wix-ms-rl.txt")


main()
