#!/usr/bin/env python3
"""Writes the licences of what an installed DSL, DSW or DSG is made of into a folder.

    notices.py <folder> --version <version> --host <target> --guest <target>
               [--windows] [--glibc <folder>]
    notices.py <folder> --of dsw --version <version> --host <target> --windows
    notices.py <folder> --of dsg --version <version> --host <target> --kernel <folder>
               [--windows] [--glibc <folder>]

For DSL it writes:

    NOTICE.txt      what is in it, who made it and where its source is
    LICENSE.txt     DSL's own licence
    licences.json, licence-texts.gz
                    the same as a list, which the licence screen of the settings shows
                    (apps/settings/common/licences)
    gpl-2.0.txt, linux-syscall-note.txt
                    the licence of the kernel
    crates.txt      every Rust crate in the programs of the host and the guest, with the texts its
                    maker ships with it
    rust-library.html
                    the notices of Rust's standard library, which is in every one of those programs,
                    as the Rust that builds the package comes with them
    guest-libraries.txt
                    the licences of the C libraries in the guest's first files
    graphics.txt    with --windows: the licences of what draws for the apps that use the GPU
    x-server.txt    but on macOS: the licences of the X server for distributions without one, and of its
                    libraries
    wix-ms-rl.txt   with --windows: the licence of the engine of setup.exe
    winfsp.txt      with --windows: the licence of WinFsp
    lgpl-2.1.txt, glibc.txt
                    on Linux: the licence of the C library inside dsl-process, and that library's
                    own notices, from the folder build-guest-process.sh writes (--glibc)

For the others it writes what of that they have, and for DSG the licences that the build of its kernel
puts beside the kernel (--kernel).

The crates are the ones Cargo resolves for the programs that are installed, for the targets those
are built for. One whose licence is not among listing.ALLOWED fails the package, and so does one that has to
be shipped with a text and has none.
"""

import argparse
import json
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
sys.path.insert(0, str(ROOT / "apps/settings/common/licences"))

import listing  # noqa: E402: it is in the folder that the settings share
from listing import crates_of, metadata, rust_notices  # noqa: E402

REPOSITORY = "https://github.com/thisisthepy/desktop-subsystem-for-everything"
# The packages whose programs are installed, by the workspace they are in and where they run. Those
# of "distribution" are linked with the C library of the distributions, not with the guest's own.
PROGRAMS = {
    "dsx": {"host": ["dsx-process"]},
    "subsystems/dsl": {
        "host": ["dsl-host-core", "dsl-host-cuda", "dsl-host-kernel"],
        "windows": ["dsl-setup-actions", "dsl-gfx"],
        "guest": ["dsl-init", "dsl-integration", "dsl-run"],
        "distribution": ["dsl-compositor", "dsl-guest-cuda", "dsl-guest-nvml", "dsl-guest-cuda-manager", "dsl-guest-cuda-services"],
    },
    # On the other hosts the settings app is no Rust program.
    "apps/settings/linux": {"linux": ["dsx-settings"]},
}
# The same for the subsystems whose guest has no program of this repository's.
OTHERS = {
    "dsw": {
        "apps/setup": {"windows": ["dsx-setup-actions"]},
        "subsystems/dsw": {"host": ["dsw-host", "dsw-host-kernel"]},
    },
    "dsg": {
        "apps/setup": {"windows": ["dsx-setup-actions"]},
        "subsystems/dsg": {"host": ["dsg-host-kernel"]},
    },
}
def crate_works(crates: list) -> list:
    return listing.crate_works(crates, {"MIT": (HERE / "mit.txt").read_text(encoding="utf-8").strip()})


def crates_text(works: list) -> str:
    texts, lines = {}, []
    for work in works:
        name = f"{work['name']} {work['version']}"
        lines.append(f"{name}: {work['licence']} ({work['page'] or 'crates.io'})")
        for _, text in work["texts"]:
            texts.setdefault(text, []).append(name)
    lines.append("")
    for text, of in texts.items():
        lines += ["=" * 80, ", ".join(sorted(set(of))), "=" * 80, "", text, ""]
    return "\n".join(lines)


def released(version: str) -> bool:
    return re.fullmatch(r"\d+\.\d+\.\d+", version) is not None


def beside(version: str, name: str) -> list:
    """Where a source is that a release has beside its packages. A development build is published
    nowhere, and the run that made it has the source."""
    if released(version):
        return [f"    {name}, at",
                f"    {REPOSITORY}/releases/tag/v{version}"]
    return ["    an artifact of the run that built this package."]


def glibc_notice(of: str, source: str, target: str, commit: str, version: str) -> list:
    """What the LGPL 2.1 asks of a program that has the library inside it (section 6): that it says
    so, has the licence with it, and that whoever has the program can link it with a changed
    library. The sources of both are offered where the package is (6d)."""
    name, package = source.split()
    processor = "arm64" if target.startswith("aarch64") else "x64"
    return [
        "",
        f"The GNU C Library (glibc), inside {of}-process",
        f"    The program {of}-process uses the GNU C Library and has it inside it. The library is",
        "    under the GNU Lesser General Public License, version 2.1 or later (lgpl-2.1.txt); its",
        "    own notices are in glibc.txt.",
        f"    It is Ubuntu's, unchanged, made from the source package {name} {package}. That",
        "    source is offered beside this package, where this package is downloaded from:",
        *beside(version, f"{of.upper()}-v{version}-glibc-source-{processor}.tar"),
        f"    You may change the library, link {of}-process with it again, and reverse engineer",
        f"    {of}-process to debug such changes. The source of {of}-process is",
        f"    {REPOSITORY}",
        f"    at commit {commit}.",
        f"    In its folder subsystems/{of} this links it with the libc.a in a folder of yours:",
        f"        {of.upper()}_VERSION=<version> cargo rustc --release --target {target} \\",
        f"            -p {of}-host-kernel --bin {of}-process -- \\",
        "            -C target-feature=+crt-static -L native=<folder>",
        f"    The program goes to /usr/lib/{of}/bin/{of}-process.",
        "    The parts of GCC's own library (libgcc, libgcc_eh) that such a program needs are inside it",
        "    too. They are under the GNU General Public License, version 3, with the GCC Runtime Library",
        "    Exception 3.1, which lets them be a part of a program under any licence.",
    ]


RUST = [
    "Rust's standard library, in {}'s programs",
    "    https://github.com/rust-lang/rust, under the Apache License 2.0 or the MIT licence. Its",
    "    notices, and those of what it is made of, are in rust-library.html.",
]
WIX = [
    "",
    "WiX Toolset (the engine of setup.exe), Copyright (c) .NET Foundation and contributors",
    "    https://github.com/wixtoolset/wix, under the Microsoft Reciprocal License",
    "    (wix-ms-rl.txt).",
]


def commit_here() -> str:
    return subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], check=True,
                          stdout=subprocess.PIPE, encoding="utf-8").stdout.strip()


def pins_of(file: Path) -> dict:
    """The names and values of a file of NAME=value lines."""
    return dict(line.split("=", 1) for line in file.read_text(encoding="utf-8").splitlines()
                if line and not line.startswith("#"))


def linux_revision() -> str:
    return next(line for line in (ROOT / "dsx/kernel/linux/revision").read_text(encoding="utf-8").splitlines()
                if line and not line.startswith("#"))


def kernel_source(target: str, version: str) -> list:
    processor = "arm64" if target.startswith("aarch64") else "x64"
    kernel = f"macos-{processor}" if "apple" in target else processor
    return ["Its source is Android's common kernel,",
            "https://android.googlesource.com/kernel/common, at commit",
            f"{linux_revision()},",
            "with what DSL adds to it and builds it with, in dsx/kernel/linux and",
            "subsystems/dsl/kernel of",
            REPOSITORY,
            f"at commit {commit_here()}.",
            *(["All of it, with how to build it, is offered beside this package:",
               *(line[4:] for line in beside(version, f"DSL-v{version}-kernel-source-{kernel}.tar.gz"))]
              if released(version) else [])]


def xnu_source(version: str) -> list:
    pins = pins_of(ROOT / "dsx/kernel/xnu/revision")
    return [f"The original is {pins['xnu_url']}",
            f"at commit {pins['xnu_revision']}. The changes, and what",
            "the kernel is built with, are in dsx/kernel/xnu of the repository below, whose history has",
            "the day of each:",
            REPOSITORY,
            f"at commit {commit_here()}.",
            "The whole source, as it was changed, is offered beside this package:",
            *(line[4:] for line in beside(version, f"DSG-v{version}-kernel-source-x64.tar.gz"))]


def dsw_notice() -> list:
    return [
        "DSW",
        "Copyright ThisIsThePy. Licensed under the Apache License 2.0 (LICENSE.txt).",
        "",
        "An independent open source project, not affiliated with or endorsed by Microsoft. Windows is",
        "a trademark of the Microsoft group of companies.",
        "",
        "Nothing of the guest's system is part of this installation. DSW reads the files of the Windows",
        "that is installed on this computer, or of an image that the user has from Microsoft, and gets",
        "the public symbols of its kernel from Microsoft's server when the user starts it. All of that",
        "is under Microsoft's own terms, and the licence to use it is the user's.",
        "",
        "The driver of the guest's disk, inside dsw-kernel.exe",
        "    It is this project's own (Apache License 2.0), and only the guest loads it. It is signed with",
        "    a certificate that was made for the one build, whose key is gone.",
        "",
    ]


def dsg_notice(version: str) -> list:
    pins = pins_of(ROOT / "dsx/kernel/xnu/revision")
    return [
        "DSG",
        "Copyright ThisIsThePy. Licensed under the Apache License 2.0 (LICENSE.txt).",
        "",
        "An independent open source project, not affiliated with or endorsed by Apple or Microsoft.",
        "macOS is a trademark of Apple Inc., registered in the U.S. and other countries.",
        "",
        "The guest's kernel (dsg-xnu)",
        "    XNU, Copyright Apple Inc., with changes of this project's. It contains Original Code and",
        "    Modifications of Original Code as defined in and that are subject to the Apple Public",
        "    Source License, version 2.0 (xnu.txt).",
        *(f"    {line}" for line in xnu_source(version)),
        "    Nothing of Apple's corecrypto is in the kernel or in that source.",
        "    It is a program of its own: dsg-kernel loads and runs it, and no program of DSG's is linked",
        "    with it.",
        "",
        "Inside the kernel",
        "    libpthread's kernel part, Copyright Apple Inc., under the same licence (libpthread.txt), from",
        f"    {pins['libpthread_url']}",
        f"    at commit {pins['libpthread_revision']}, unchanged.",
        "    A part of libdispatch, Copyright Apple Inc., under the Apache License 2.0 (LICENSE.txt), from",
        f"    {pins['libdispatch_url']}",
        f"    at commit {pins['libdispatch_revision']}, unchanged.",
        "    BearSSL, Copyright (c) Thomas Pornin, under the MIT licence (bearssl.txt).",
        "    Monocypher, Copyright (c) Loup Vaillant, under the BSD-2-Clause licence or CC0 (monocypher.md).",
        "    Headers of minidarwin, under the MIT licence (minidarwin.txt).",
        "",
        "The first program (dsg-first-program)",
        "    This project's own, which says one line and ends (Apache License 2.0).",
        "",
    ]


def other_notice(of: str, windows: bool, glibc: str, target: str, version: str) -> str:
    """The notice of a subsystem whose guest has no program of this repository's."""
    name = of.upper()
    parts = dsw_notice() if of == "dsw" else dsg_notice(version)
    parts += [f"Rust crates in {name}'s programs", "    crates.txt lists them, with their licences.", "",
              *(line.format(name) for line in RUST)]
    if glibc:
        parts += glibc_notice(of, glibc, target, commit_here(), version)
    return "\n".join(parts + (WIX if windows else [])) + "\n"


def notice(windows: bool, glibc: str, target: str, version: str) -> str:
    commit = commit_here()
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
        "    Linux, under the GNU General Public License, version 2 only (gpl-2.0.txt), with the note on",
        "    system calls of its makers (linux-syscall-note.txt).",
        *(f"    {line}" for line in kernel_source(target, version)),
        "    It is a program of its own: dsl-kernel loads and runs it, and no program of DSL's is linked",
        "    with it.",
        "",
        "Rust crates in DSL's programs",
        "    crates.txt lists them, with their licences.",
        "",
        *(line.format("DSL") for line in RUST),
        "",
        "musl, LLVM's libunwind and libxkbcommon, in the guest's first files",
        "    guest-libraries.txt has their licences.",
    ]
    if "apple" not in target:
        parts += [
            "",
            "Xwayland, with its libraries and keyboard layouts, in x-server",
            "    It shows the X11 apps of a distribution that has no X server. x-server.txt has the",
            "    licences, and x-server/VERSIONS the versions. It is a program of its own, for the",
            "    distributions, and no program of DSL's is linked with it.",
        ]
    if glibc:
        parts += glibc_notice("dsl", glibc, target, commit, version)
    if windows:
        winfsp = json.loads((HERE.parent / "windows/winfsp.json").read_text(encoding="utf-8"))
        parts += [
            "",
            "gfxstream, Mesa and what they are made of, in dsl-gfx.exe and graphics\\libvulkan_dsl.so",
            "    graphics.txt says which of them is in which, where they are from, and has their licences.",
            "",
            "WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos",
            "    https://github.com/winfsp/winfsp",
            f"    Setup installs its official package, version {winfsp['version']}, unchanged, beside DSL.",
            "    It has its own licence, the GNU General Public License, version 3, with an exception for",
            "    free software (winfsp.txt). Its source is",
            f"    https://github.com/winfsp/winfsp/tree/{winfsp['release']}",
            *WIX,
        ]
    return "\n".join(parts) + "\n"


# --- The list of the licence screen.

def assigned(file: str, name: str) -> str:
    """The value a script gives a name."""
    return re.search(rf'^{name}="?([^"\s]+)"?$', (ROOT / file).read_text(encoding="utf-8"), re.M)[1]


def revisions() -> dict:
    """What works.toml calls the pinned revisions."""
    xnu = pins_of(ROOT / "dsx/kernel/xnu/revision")
    return {"linux": linux_revision(),
            "gfxstream": assigned("dsx/hal/graphics/renderer/fetch.sh", "gfxstream_revision"),
            "aemu": assigned("dsx/hal/graphics/renderer/fetch.sh", "aemu_revision"),
            "mesa": assigned("subsystems/dsl/guest/graphics/driver.sh", "mesa_revision"),
            **{name.removesuffix("_revision"): value for name, value in xnu.items() if name.endswith("_revision")}}


def works_here() -> list:
    return tomllib.loads((HERE / "works.toml").read_text(encoding="utf-8"))["work"]


def host_of(target: str) -> str:
    return "windows" if "windows" in target else "macos" if "apple" in target else "linux"


def is_in(work: dict, of: str, host: str) -> bool:
    """Whether the package of a subsystem for a host has the work."""
    return of in work.get("of", [of]) and ("on" not in work or host in work["on"] or f"{of}:{host}" in work["on"])


def offers(of: str, target: str, version: str, glibc: str) -> dict:
    """Where the source of each work is whose licence asks for it, in the words of NOTICE.txt."""
    winfsp = json.loads((HERE.parent / "windows/winfsp.json").read_text(encoding="utf-8"))
    return {
        "kernel": lambda: kernel_source(target, version),
        "xnu": lambda: xnu_source(version),
        "glibc": lambda: [line.strip() for line in glibc_notice(of, glibc, target, commit_here(), version)[2:]],
        "gcc": lambda: ["The parts of it that the compiler puts into a program are in these programs, unchanged. The",
                        "GCC Runtime Library Exception lets them be a part of a program under any licence. Its source is",
                        "https://gcc.gnu.org/git/gcc.git"],
        "winfsp": lambda: [f"Setup installs its official package, version {winfsp['version']}, unchanged. Its source is",
                           f"https://github.com/winfsp/winfsp/tree/{winfsp['release']}"],
        "wix": lambda: ["It is unchanged. Its source is", "https://github.com/wixtoolset/wix"],
    }


def text_named(folder: Path, name: str) -> tuple:
    """A text of works.toml, with its title."""
    file, _, heading = name.partition("#")
    if file.startswith("rust:"):
        file = file.removeprefix("rust:")
        return file, listing.read(rust_notices().parent / "licenses" / file)
    text = listing.read(folder / file)
    if heading:
        found = listing.sections(text)
        if heading not in found:
            raise listing.Wrong(f"{file} has nothing under \"{heading}\"")
        # The file has those of many, so its name would not say whose this is.
        return heading.split(" (http")[0].split(", ")[0], found[heading]
    return file, text


def listed(folder: Path, of: str, target: str, version: str, glibc: str, crates: list) -> list:
    """The works of the package whose files are in `folder`."""
    pinned, offered, found = revisions(), offers(of, target, version, glibc), []
    for work in works_here():
        if not is_in(work, of, host_of(target)):
            continue
        one = {key: work[key] for key in ("id", "name", "group", "licence", "holders", "purpose", "page") if key in work}
        one["texts"] = [text_named(folder, name) for name in work["text"]]
        one["source"] = work["source"].format(**pinned)
        if "people" in work:
            one["people"] = work["people"].format(**pinned)
        if "changes" in work:
            one["changes"] = f"{REPOSITORY}/tree/{commit_here()}/{work['changes']}"
        if "offer" in work:
            one["offer"] = "\n".join(offered[work["offer"]]())
        found.append(one)
    rust = rust_notices()
    return found + listing.rust_works(rust.read_text(encoding="utf-8"), listing.rust_licences(rust), "rust") + crates


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("--of", choices=("dsl", *OTHERS), default="dsl", help="the subsystem of the package")
    parser.add_argument("--version", required=True, help="the version of the package, as a release has it")
    parser.add_argument("--host", required=True, help="the target of the host's programs")
    parser.add_argument("--guest", help="the target of the guest's programs")
    parser.add_argument("--kernel", type=Path, help="the folder of the licences of DSG's kernel")
    parser.add_argument("--windows", action="store_true", help="also what only setup.exe has")
    parser.add_argument("--glibc", type=Path, help="what build-guest-process.sh says of the C library")
    options = parser.parse_args()
    if (options.of == "dsl") != (options.guest is not None):
        sys.exit("notices.py: --guest is for DSL, and DSL needs it")
    if (options.of == "dsg") != (options.kernel is not None):
        sys.exit("notices.py: --kernel is for DSG, and DSG needs it")
    if ("linux" in options.host) != (options.glibc is not None):
        sys.exit("notices.py: --glibc is for the packages of Linux, where the program of a guest's process has glibc inside it")
    glibc = (options.glibc / "source").read_text(encoding="utf-8").strip() if options.glibc else ""
    if options.glibc and len(glibc.split()) != 2:
        sys.exit(f"notices.py: {options.glibc / 'source'} names no source package and version")
    if not re.fullmatch(r"\d+\.\d+\.\d+(-dev\.\d+)?", options.version):
        sys.exit(f"notices.py: \"{options.version}\" is neither a release's version nor a development build's")
    sides = [("host", options.host)]
    if options.guest:
        sides += [("guest", options.guest), ("distribution", options.guest.replace("-musl", "-gnu"))]
    if options.windows:
        sides.append(("windows", options.host))
    if "linux" in options.host:
        sides.append(("linux", options.host))
    crates = {}
    for workspace, programs in OTHERS.get(options.of, PROGRAMS).items():
        for side, target in sides:
            if side in programs:
                for crate in crates_of(metadata(ROOT / workspace, target), programs[side]):
                    crates[(crate["name"], crate["version"])] = crate
    options.folder.mkdir(parents=True, exist_ok=True)

    def write(name: str, text: str):
        (options.folder / name).write_text(text, encoding="utf-8", newline="\n")

    if options.of == "dsl":
        write("NOTICE.txt", notice(options.windows, glibc, options.host, options.version))
    else:
        write("NOTICE.txt", other_notice(options.of, options.windows, glibc, options.host, options.version))
    works = crate_works(list(crates.values()))
    write("crates.txt", crates_text(works))
    shutil.copyfile(rust_notices(), options.folder / "rust-library.html")
    shutil.copyfile(ROOT / "LICENSE", options.folder / "LICENSE.txt")
    if options.of == "dsl":
        for text in ("gpl-2.0.txt", "linux-syscall-note.txt", "guest-libraries.txt"):
            shutil.copyfile(HERE / text, options.folder / text)
        # On macOS the apps have no windows yet, so there is no X server either.
        if "apple" not in options.host:
            shutil.copyfile(HERE / "x-server.txt", options.folder / "x-server.txt")
    if options.kernel:
        texts = sorted(options.kernel.iterdir())
        if not texts:
            sys.exit(f"notices.py: {options.kernel} has no licence of the kernel")
        for text in texts:
            shutil.copyfile(text, options.folder / text.name)
    if options.glibc:
        shutil.copyfile(HERE / "lgpl-2.1.txt", options.folder / "lgpl-2.1.txt")
        shutil.copyfile(options.glibc / "copyright", options.folder / "glibc.txt")
    if options.windows:
        for text in ("wix-ms-rl.txt", *(["winfsp.txt", "graphics.txt"] if options.of == "dsl" else [])):
            shutil.copyfile(HERE / text, options.folder / text)
    listing.write(options.folder, options.of.upper(),
                  listed(options.folder, options.of, options.host, options.version, glibc, works))


if __name__ == "__main__":
    try:
        main()
    except listing.Wrong as why:
        listing.fail(why)
