#!/usr/bin/env bash
# Fetches what the build and the tests need on Windows and Linux takes from its distribution: LLVM's
# headers, library and assembler, and lavapipe. Both are pinned with their checksum in `revision`.
# Runs in Git Bash.
#
#   tools.sh <x64|arm64> <folder>    makes <folder>/llvm and <folder>/lavapipe
set -euo pipefail

processor="$1"
work="$2"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../revision
. "$here/../revision"

download() {
    curl -fsSL --retry 5 -o "$2" "$1"
    echo "$3  $2" | sha256sum -c -
}

mkdir -p "$work"
if [[ ! -e "$work/llvm/bin/LLVM-C.dll" ]]; then
    name="llvm_$processor" sha="llvm_${processor}_sha256"
    download "$llvm_url/${!name/+/%2B}.tar.xz" "$work/llvm.tar.xz" "${!sha}"
    rm -rf "$work/llvm"
    mkdir "$work/llvm"
    # Windows' own tar: the few files of the 900 MB that are needed
    "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -xf "$(cygpath -w "$work/llvm.tar.xz")" -C "$(cygpath -w "$work/llvm")" --strip-components 1 \
        "${!name}/bin/LLVM-C.dll" "${!name}/bin/llvm-as.exe" "${!name}/include/llvm-c" "${!name}/include/llvm/Config"
    rm "$work/llvm.tar.xz"
fi
if [[ ! -e "$work/lavapipe/vulkan_lvp.dll" ]]; then
    name="lavapipe_$processor" sha="lavapipe_${processor}_sha256"
    download "$lavapipe_url/${!name}" "$work/lavapipe.7z" "${!sha}"
    7z x -y "-o$(cygpath -w "$work/lavapipe")" "$(cygpath -w "$work/lavapipe.7z")" > /dev/null
    rm "$work/lavapipe.7z"
fi
