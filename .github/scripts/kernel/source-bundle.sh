#!/usr/bin/env bash
# Writes the complete source of a kernel that DSL's packages carry as one tarball. A release has it
# beside the packages: the GPL 2.0 asks that whoever is given the kernel can get what it is built from.
#
#   source-bundle.sh <x86_64|arm64|arm64-macos> <configuration> <file>
#
# It runs after core-build.sh, whose DSX_KERNEL_SRC has the kernel's source at the pinned revision,
# and after the build, whose .config is <configuration>. The tarball holds:
#
#   linux/                   Android's common kernel at that revision, as it was fetched
#   dsx/kernel/linux/        the architecture, the patches and the script that builds it
#   subsystems/dsl/kernel/   DSL's options and its script
#   config                   the configuration the kernel was built with
#   README                   how to build the same kernel again
set -euo pipefail

usage="usage: source-bundle.sh <x86_64|arm64|arm64-macos> <configuration> <file>"
name="${1:?$usage}"
config="${2:?$usage}"
out="${3:?$usage}"
case "$name" in
    x86_64 | arm64) build="DSX_KERNEL_ARCH=$name" ;;
    arm64-macos) build="DSX_KERNEL_ARCH=arm64 DSX_KERNEL_HOST=macos" ;;
    *) echo "$usage" >&2; exit 2 ;;
esac
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
src="${DSX_KERNEL_SRC:?DSX_KERNEL_SRC names the source that core-build.sh fetched}"
revision="$(grep -v '^#' "$repo/dsx/kernel/linux/revision" | tr -d '[:space:]')"
[[ -s "$config" ]] || { echo "source-bundle.sh: there is no configuration $config" >&2; exit 1; }
[[ "$(git -C "$src" rev-parse HEAD)" == "$revision" ]] \
    || { echo "source-bundle.sh: $src is not at $revision" >&2; exit 1; }

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
# The files of the commit, without what the build put among them or changed.
mkdir "$stage/linux"
git -C "$src" archive --format=tar HEAD | tar -x -C "$stage/linux"
git -C "$repo" archive --format=tar HEAD dsx/kernel/linux subsystems/dsl/kernel LICENSE | tar -x -C "$stage"
cp "$config" "$stage/config"
cat > "$stage/README" <<README
The kernel that Desktop Subsystem for Linux runs (vmlinux, for $name), and all it is built from.

linux/          Android's common kernel at commit
                $revision
                (https://android.googlesource.com/kernel/common)
dsx/, subsystems/
                what the project adds to it and builds it with, from commit
                $(git -C "$repo" rev-parse HEAD) of
                https://github.com/thisisthepy/desktop-subsystem-for-everything
config          the configuration the kernel was built with, which these steps make again

The kernel is under the GNU General Public License, version 2 only (linux/COPYING). To build it on
Linux, with clang, lld, llvm, flex, bison, bc, libelf's headers, pahole and git:

    git -C linux init
    $build DSX_KERNEL_SRC=\$PWD/linux DSX_KERNEL_OUT=\$PWD/out \\
        bash subsystems/dsl/kernel/build.sh vmlinux

It is out/vmlinux. It goes in the place of the vmlinux beside DSL's programs.
README
mkdir -p "$(dirname "$out")"
tar -C "$stage" --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -czf "$out" \
    linux dsx subsystems LICENSE config README
ls -l "$out"
