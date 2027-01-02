# SPDX-License-Identifier: Apache-2.0
"""Puts the guest's system together from what was built: its folders, the files of etc/, and two volumes.

The kernel has the first as its root, and reads it alone. The second is for what the user writes, as on a
Mac: the first process mounts a copy of it at System/Volumes/Data, where the root's links lead. So a new
release brings a new system, and the user's files stay as they are. In the root that folder has the same
files, for a guest that is started without the second."""

import os
import shutil
import subprocess
import sys

# A Mac's own names, and where its system has what is written.
FOLDERS = {
    "bin": 0o755, "sbin": 0o755, "dev": 0o755, "usr/bin": 0o755, "usr/sbin": 0o755,
    "usr/lib": 0o755, "usr/libexec": 0o755, "usr/share": 0o755, "System/Volumes": 0o755,
}
DATA = "System/Volumes/Data"
DATA_FOLDERS = {
    "": 0o755, "usr/local/bin": 0o755, "opt": 0o755, "Library": 0o755, "Users": 0o755,
    "Volumes": 0o755, "Applications": 0o755, "private/etc": 0o755, "private/tmp": 0o1777,
    "private/var/tmp": 0o1777, "private/var/root": 0o750, "private/var/run": 0o755,
    "private/var/log": 0o755, "private/var/db": 0o755, "private/var/empty": 0o755,
}
LINKS = {
    "etc": "private/etc", "tmp": "private/tmp", "var": "private/var",
    "usr/local": f"../{DATA}/usr/local",
    **{name: f"{DATA}/{name}" for name in ("private", "opt", "Library", "Users", "Volumes", "Applications")},
}


def folders(wanted, into):
    for name, mode in wanted.items():
        (into / name).mkdir(parents=True, exist_ok=True)
        (into / name).chmod(mode)


def own_users(etc):
    """What root's programs read of the users: the same as everybody's, with a class and two times more,
    which say nothing here."""
    lines = (etc / "passwd").read_text().splitlines()
    users = [line.split(":") for line in lines if line and not line.startswith("#")]
    (etc / "master.passwd").write_text(
        "".join(":".join([*user[:4], "", "0", "0", *user[4:]]) + "\n" for user in users))


def assemble(here, built, into):
    """The system's folder, made anew."""
    shutil.rmtree(into, ignore_errors=True)
    shutil.copytree(built, into, symlinks=True)
    data = into / DATA
    data.mkdir(parents=True)
    if (into / "private").exists():
        (into / "private").rename(data / "private")
    for file in sorted((here / "etc").iterdir()):
        target = data / "private/etc" / file.name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(file.read_bytes().replace(b"\r\n", b"\n"))
    own_users(data / "private/etc")
    for path in into.rglob("*"):
        # What made it here decides nothing about who may write in the guest.
        if not path.is_symlink():
            path.chmod(0o755 if path.is_dir() or os.access(path, os.X_OK) else 0o644)
    (data / "private/etc/master.passwd").chmod(0o600)
    (data / "private/etc/sudoers").chmod(0o440)
    # They have root's rights whoever starts them, and decide themselves what they do with them.
    for name in ("sudo", "login", "su", "passwd"):
        if (into / "usr/bin" / name).exists():
            (into / "usr/bin" / name).chmod(0o4755)
    into.chmod(0o755)
    folders(FOLDERS, into)
    folders(DATA_FOLDERS, data)
    for name, target in LINKS.items():
        (into / name).symlink_to(target)
    return into


def images(repository, folder, system, data):
    """The two volumes. They are made with the program that every kernel of this kind has its root made
    with. That of the data is small, and grows to the size of its disk as it is mounted."""
    program = [sys.executable, str(repository / "dsx/kernel/xnu/tools/hfs_image.py")]
    subprocess.run([*program, str(folder), str(system), "--name", "System", "--read-only"], check=True)
    subprocess.run([*program, str(folder / DATA), str(data), "--name", "Data", "--size", "32"], check=True)
