# SPDX-License-Identifier: Apache-2.0
"""Builds the lowest layer of DSG's user space from published sources, on Linux without a Mac:

    build.py fetch      the sources at the pinned revisions, with this repository's patches
    build.py headers    also the kernel folder's tools and the headers everything is compiled with
    build.py build      also dyld, libSystem and its members, libc++, libobjc, the shell and the tools
    build.py check      also what is checked of the files (tools/check.py)
    build.py system     also the guest's system as the kernel takes it: <work>/out/system.hfs, and
                        data.hfs, which each user's own disk begins as

It needs an x86_64 Linux with what dsx/kernel/xnu/build.sh needs, and rpcgen. The files are in
<work>/root, the licences that go wherever they go in <work>/out/licences, and what failed in
<work>/out/summary.txt. A library that fails does not stop the
others.

DSX_DSG_WORK    the folder for everything that is fetched and built, by default
                .scratch/dsg-userland/work
DSX_DSG_JOBS    compilers at once, by default one for each processor
"""

import hashlib
import os
import pathlib
import platform
import shutil
import subprocess
import sys
import traceback

HERE = pathlib.Path(__file__).resolve().parent
REPOSITORY = HERE.parent.parent.parent
sys.path.insert(0, str(HERE / "tools"))

from builder import Builder  # noqa: E402
from check import Check  # noqa: E402
from headers import Headers  # noqa: E402
import licences  # noqa: E402
from libraries import Libraries  # noqa: E402
from programs import Programs  # noqa: E402
import system  # noqa: E402

KERNEL = REPOSITORY / "dsx/kernel/xnu"
STAGES = ("fetch", "headers", "build", "check", "system")
# What is not fetched whole: most of these projects is not needed, and some is large.
FOLDERS = {"Libm": "Source"}
# Which source a folder of patches/ is for.
PATCHED = {"dyld": "dyld", "Libinfo": "Libinfo", "ncurses": "ncurses", "objc4": "objc4", "text_cmds": "text_cmds", "xnu-libsyscall": "xnu"}


def pins(path):
    result = {}
    for line in path.read_text().splitlines():
        if line and not line.startswith("#"):
            name, value = line.split("=", 1)
            result[name] = value
    return result


def git(folder, *arguments):
    return subprocess.run(
        ["git", "-C", str(folder), *map(str, arguments)], check=True, text=True,
        stdout=subprocess.PIPE).stdout.strip()


def fetch(name, url, revision, folders, into):
    """One commit of a repository, and nothing else in its folder."""
    if not (into / ".git").exists():
        into.mkdir(parents=True, exist_ok=True)
        git(into, "init", "-q")
        git(into, "remote", "add", "origin", url)
        git(into, "config", "core.autocrlf", "false")
        if folders:
            git(into, "config", "remote.origin.promisor", "true")
            git(into, "config", "remote.origin.partialclonefilter", "blob:none")
    if folders:
        # The list may have grown since the folder was made.
        git(into, "sparse-checkout", "set", "--cone", *folders.split())
    done = subprocess.run(["git", "-C", str(into), "rev-parse", "-q", "--verify", "HEAD"],
                          text=True, stdout=subprocess.PIPE)
    if done.stdout.strip() != revision:
        few = ["--filter=blob:none"] if folders else []
        git(into, "fetch", "-q", "--depth", "1", *few, "origin", revision)
        git(into, "checkout", "-q", "-f", "--detach", revision)
    # Patches are applied to what was published.
    git(into, "reset", "-q", "--hard")
    git(into, "clean", "-fdxq")
    print(name, revision, flush=True)


def kernel_tree(kernel, src):
    """The kernel's sources without the hosted changes, and without any folder called corecrypto,
    which is the name dsx/kernel/xnu/build.sh knows them by too."""
    target = src / "xnu"
    shutil.rmtree(target, ignore_errors=True)
    target.mkdir(parents=True)
    archive = subprocess.Popen(
        ["git", "-C", str(kernel / "src"), "archive", "HEAD"], stdout=subprocess.PIPE)
    subprocess.run(
        ["tar", "-x", "-C", str(target), "--exclude=corecrypto"], stdin=archive.stdout, check=True)
    if archive.wait():
        raise RuntimeError("git archive failed")
    # The folder's name is a habit of Apple's. What counts is the licence.
    left = [str(path.relative_to(target)) for path in target.rglob("*")
            if path.is_file() and not path.is_symlink()
            and b"Internal Use License" in path.read_bytes()]
    if left:
        raise RuntimeError(f"files under corecrypto's licence were not left out: {left}")


def fetch_all(work, kernel, ours, theirs):
    src = work / "src"
    patches = sorted(
        path for name in PATCHED for path in (REPOSITORY / "patches" / name).glob("*.patch"))
    state = hashlib.sha256(b"".join(path.read_bytes() for path in (
        HERE / "revision", HERE / "build.py", KERNEL / "revision", *patches))).hexdigest()
    mark = work / "fetched"
    if mark.exists() and mark.read_text() == state:
        return
    mark.unlink(missing_ok=True)
    subprocess.run(["bash", str(KERNEL / "build.sh"), "fetch"], check=True,
                   env={**os.environ, "DSX_XNU_WORK": str(kernel)})
    kernel_tree(kernel, src)
    for name in ("libdispatch", "libpthread", "bearssl"):
        fetch(name, theirs[f"{name}_url"], theirs[f"{name}_revision"], "", src / name)
    for key in ours:
        if key.endswith("_url"):
            name = key[:-len("_url")]
            fetch(name, ours[key], ours[f"{name}_revision"],
                  ours.get(f"{name}_folders", FOLDERS.get(name, "")), src / name)
    for patch in patches:
        folder = src / PATCHED[patch.parent.name]
        print("applying", patch.relative_to(REPOSITORY), flush=True)
        # Outside of a repository of its own, git would take the paths for this repository's.
        subprocess.run(["patch", "-p1", "--fuzz=0", "-s", "-i", str(patch)], cwd=folder, check=True)
    mark.write_text(state)


def finish(builder, wrong):
    text = builder.summary()
    if wrong is not None:
        text += "\n" + ("the files are as they should be\n" if not wrong else
                        f"{len(wrong)} things are wrong with the files:\n"
                        + "".join(f"  {line}\n" for line in wrong))
    (builder.out / "summary.txt").write_text(text)
    print(text)
    return 1 if builder.failures or wrong else 0


def main():
    stage = sys.argv[1] if len(sys.argv) == 2 else ""
    if stage not in STAGES:
        print(__doc__, file=sys.stderr)
        return 2
    if (platform.system(), platform.machine()) != ("Linux", "x86_64"):
        print("this is built on Linux on x86_64", file=sys.stderr)
        return 2
    work = pathlib.Path(
        os.environ.get("DSX_DSG_WORK") or REPOSITORY / ".scratch/dsg-userland/work").resolve()
    work.mkdir(parents=True, exist_ok=True)
    jobs = int(os.environ.get("DSX_DSG_JOBS") or os.cpu_count())
    kernel = work / "xnu"
    ours, theirs = pins(HERE / "revision"), pins(KERNEL / "revision")

    fetch_all(work, kernel, ours, theirs)
    if stage == "fetch":
        return 0

    missing = [name for name in ("clang-20", "rpcgen", "unifdef", "perl", "patch", "bison", "make", "tic", "cc")
               if not shutil.which(name)]
    if missing:
        print("not found:", *missing, file=sys.stderr)
        return 2
    llvm = pathlib.Path(subprocess.run(
        ["clang-20", "-print-prog-name=clang"], check=True, text=True,
        stdout=subprocess.PIPE).stdout.strip()).parent
    # mig and the availability headers of this release. The kernel itself is not built, so what its
    # compiler cannot tell it does not matter.
    subprocess.run(["bash", str(KERNEL / "build.sh"), "headers"], check=True, env={
        **os.environ, "DSX_XNU_WORK": str(kernel), "DSX_XNU_JOBS": str(jobs),
        "DSX_XNU_TYPES_NOT_KEPT_APART": "1"})
    shutil.rmtree(work / "out", ignore_errors=True)
    shutil.rmtree(work / "obj", ignore_errors=True)
    (work / "obj").mkdir()
    builder = Builder(HERE, work, theirs["macos_version"], llvm, jobs)
    for step, what in Headers(HERE, work / "src", work / "sdk", kernel, llvm, jobs).make():
        builder.log("headers", f"### {step}\n{what}\n")
        builder.fail("headers", step, what)
    if stage == "headers":
        return finish(builder, None)

    libraries = Libraries(builder, {**theirs, **ours}, kernel)
    libraries.make()
    programs = Programs(builder, {**theirs, **ours})
    programs.make()
    # Whoever is given the files is given these.
    for name in licences.write(work / "src", {**theirs, **ours}, builder.out / "licences"):
        builder.fail("licences", name, "error: neither the source nor a file of it names a licence")
    wrong = None
    if stage in ("check", "system"):
        try:
            wrong = Check(builder, libraries.members).make(programs.files())
        except Exception:  # noqa: BLE001: the summary of the build is still written
            wrong = [traceback.format_exc()]
    failed = finish(builder, wrong)
    # What failed is said and is a failure of the whole, and what there is can be looked at all the same.
    if stage == "system" and all((builder.root / name).exists() for name in ("usr/lib/dyld", "sbin/launchd")):
        system.images(REPOSITORY, system.assemble(HERE, builder.root, work / "system"),
                      builder.out / "system.hfs", builder.out / "data.hfs")
    return failed


if __name__ == "__main__":
    sys.exit(main())
