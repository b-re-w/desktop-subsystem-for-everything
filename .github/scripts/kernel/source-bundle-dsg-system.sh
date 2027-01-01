#!/usr/bin/env bash
# Writes the complete source of the guest's system that DSG has (dsg-system and dsg-data) as one tarball. A
# release has it beside the packages: the Apple Public Source License 2.0 asks that whoever is given the
# programs can get the source of them, with what was changed.
#
#   source-bundle-dsg-system.sh <file>
#
# It runs after subsystems/dsg/userland/build.py, whose DSX_DSG_WORK has everything that was fetched, with the
# changes in it. The tarball holds:
#
#   src/        each project at its commit, with this project's changes (patches/), as it was compiled
#   subsystems/dsg/, dsx/, patches/
#               what this project adds and builds it with
#   README      how to build the same system again
#
# A file of Apple's corecrypto stops this script: it may not be handed on, and nothing is made with it.
set -euo pipefail

out="${1:?usage: source-bundle-dsg-system.sh <file>}"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
work="${DSX_DSG_WORK:?DSX_DSG_WORK names the folder that build.py fetched into}"
[[ -s "$work/out/system.hfs" ]] || { echo "source-bundle-dsg-system.sh: $work has no system" >&2; exit 1; }

if grep -rlI "Internal Use License" "$work/src" --exclude-dir=.git; then
    echo "source-bundle-dsg-system.sh: these are of Apple's corecrypto, which may not be handed on" >&2
    exit 1
fi
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
git -C "$repo" archive --format=tar HEAD dsx/kernel/xnu dsx/kernel/linux/arch/hosted/include \
    dsx/protocol/host_api.proto subsystems/dsg/userland subsystems/dsg/protocol patches LICENSE | tar -x -C "$stage"
cat > "$stage/README" <<README
The guest's system of DSG (dsg-system and dsg-data, for x86_64), and all it is built from.

src/            each project at the commit that subsystems/dsg/userland/revision or
                dsx/kernel/xnu/revision names, with the changes of patches/ in it
the others      what this project changes, adds and builds it with, from commit
                $(git -C "$repo" rev-parse HEAD) of
                https://github.com/thisisthepy/desktop-subsystem-for-everything

Each project has its own licence in it. The licences of all of them are in system.txt beside DSG's
programs. To build the system on Linux on x86_64, with what the first lines of
subsystems/dsg/userland/build.py name:

    python3 subsystems/dsg/userland/build.py system

It gets the same commits again, and says where the two files are.
README
mkdir -p "$(dirname "$out")"
# The two folders are packed from where they are: a copy of them would take as much room again.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 --exclude=.git -czf "$out" \
    -C "$work" src -C "$stage" dsx subsystems patches LICENSE README
ls -l "$out"
