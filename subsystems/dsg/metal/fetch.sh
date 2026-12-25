#!/usr/bin/env bash
# Fetches indium and the Vulkan headers at the revisions that `revision` pins, and puts the patches
# of patches/indium/ on indium:
#
#   fetch.sh [folder]    by default .scratch/metal
#
# CMakeLists.txt builds from the same folder (DSG_METAL_SOURCES).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
# shellcheck source=revision
. "$here/revision"

work="${1:-$repo/.scratch/metal}"
mkdir -p "$work"

# Fetches one repository of `revision` into a folder, at its commit and with nothing else in it.
fetch() {
    local name="$1" into="$2" url revision
    url="${1}_url" revision="${1}_revision"
    url="${!url}" revision="${!revision}"
    if [[ ! -e "$into/.git" ]]; then
        git init -q "$into"
        git -C "$into" remote add origin "$url"
        git -C "$into" config core.autocrlf false
    fi
    if ! git -C "$into" cat-file -e "$revision^{commit}" 2>/dev/null; then
        git -C "$into" fetch -q --depth 1 origin "$revision"
    fi
    git -C "$into" checkout -q -f --detach "$revision"
    git -C "$into" clean -fdxq
    echo "$name $revision"
}

# The sources are written again only when a revision or a patch changed, so that a build goes on
# where the last one stopped.
stamp="$(cat "$here/revision" "$repo"/patches/indium/*.patch | tr -d '\r' | sha256sum | cut -d' ' -f1)"
if [[ "$(cat "$work/fetched" 2>/dev/null || true)" == "$stamp" ]]; then
    exit 0
fi
rm -f "$work/fetched"
fetch vulkan_headers "$work/vulkan-headers"
fetch indium "$work/indium"
for patch in "$repo"/patches/indium/*.patch; do
    echo "applying $(basename "$patch")"
    # a checkout on Windows may have given the patch other line ends
    tr -d '\r' < "$patch" | git -C "$work/indium" apply
done
echo "$stamp" > "$work/fetched"
