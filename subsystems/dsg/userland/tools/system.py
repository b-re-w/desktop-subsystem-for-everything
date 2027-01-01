# SPDX-License-Identifier: Apache-2.0
"""Puts the guest's system together from what was built: its folders, the files of etc/, and the
volume that the kernel has as its root."""

import os
import pathlib
import shutil
import subprocess
import sys

# A Mac's own names, and where its system has what is written.
FOLDERS = {
    "bin": 0o755, "sbin": 0o755, "dev": 0o755, "usr/bin": 0o755, "usr/sbin": 0o755,
    "usr/lib": 0o755, "usr/share": 0o755, "usr/local": 0o755, "Library": 0o755, "System": 0o755,
    "Users": 0o755, "Volumes": 0o755, "Applications": 0o755, "private/etc": 0o755,
    "private/tmp": 0o1777, "private/var/tmp": 0o1777, "private/var/root": 0o750,
    "private/var/run": 0o755, "private/var/log": 0o755, "private/var/db": 0o755,
    "private/var/empty": 0o755,
}
LINKS = {"etc": "private/etc", "tmp": "private/tmp", "var": "private/var"}


def assemble(here, built, into):
    """The system's folder, made anew."""
    shutil.rmtree(into, ignore_errors=True)
    shutil.copytree(built, into, symlinks=True)
    for name, mode in FOLDERS.items():
        folder = into / name
        folder.mkdir(parents=True, exist_ok=True)
        # What made it here decides nothing about who may write in the guest.
        for above in (folder, *folder.parents):
            if above == into.parent:
                break
            if above not in [into / other for other in FOLDERS]:
                above.chmod(0o755)
        folder.chmod(mode)
    for name, target in LINKS.items():
        (into / name).symlink_to(target)
    for file in sorted((here / "etc").iterdir()):
        target = into / "private/etc" / file.name
        target.write_bytes(file.read_bytes().replace(b"\r\n", b"\n"))
        target.chmod(0o644)
    for path in into.rglob("*"):
        if path.is_file() and not path.is_symlink():
            # Programs and libraries may be run, and nobody but root writes any of it.
            path.chmod(0o755 if os.access(path, os.X_OK) else 0o644)
    return into


def image(repository, folder, file):
    """The volume. It is made with the program that every kernel of this kind has its root made with."""
    subprocess.run([sys.executable, str(repository / "dsx/kernel/xnu/tools/hfs_image.py"),
                    str(folder), str(file)], check=True)
    return pathlib.Path(file)
