#!/usr/bin/env bash
# Fetches one distribution's pinned image into .scratch/dsl-distros/, checks its SHA-256
# against `pins`, and unpacks its user space into a folder of its own, unchanged.
#
#   fetch.sh <id> [processor]     processor is x86_64 (the default) or arm64
#
# Prints the folder of the user space when it is done. An image whose sum differs is deleted
# and nothing is unpacked. A rootfs tarball is unpacked as it is; from an ISO the live system's
# squashfs (casper/filesystem.squashfs) is unpacked, which is the user space the installer
# copies. Unpacking keeps owners, modes, links and extended attributes, so it runs as root
# (or under fakeroot when only the listing of files matters).
set -euo pipefail

id="${1:?usage: fetch.sh <id> [x86_64|arm64]}"
arch="${2:-x86_64}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
read -r kind sum url < <(awk -v id="$id" -v arch="$arch" \
    '$1 == id && $2 == arch { print $3, $4, $5 }' <(tr -d '\r' < "$here/pins")) || true
if [[ -z "${url:-}" ]]; then
    echo "no pinned image of $id for $arch" >&2
    exit 2
fi

work="$repo/.scratch/dsl-distros/$id-$arch"
image="$work/${url##*/}"
root="$work/root"
mkdir -p "$work"
if [[ ! -e "$image" ]]; then
    echo "fetching $url" >&2
    curl -fL --retry 3 -o "$image.part" "$url"
    mv "$image.part" "$image"
fi
if ! echo "$sum  $image" | sha256sum -c --status; then
    echo "$image does not have the pinned SHA-256 $sum; deleted" >&2
    rm -f "$image"
    exit 1
fi

if [[ ! -e "$work/.unpacked" ]]; then
    rm -rf "$root"
    mkdir -p "$root"
    case "$kind" in
        rootfs)
            tar --numeric-owner --xattrs --xattrs-include='*' --acls -xJf "$image" -C "$root"
            ;;
        iso)
            squash="$work/filesystem.squashfs"
            bsdtar -xOf "$image" casper/filesystem.squashfs > "$squash"
            unsquashfs -f -d "$root" -xattrs "$squash"
            rm -f "$squash"
            ;;
        *)
            echo "unknown kind $kind in pins" >&2
            exit 2
            ;;
    esac
    # The marker sits beside the user space, not in it, so the tree stays the publisher's.
    touch "$work/.unpacked"
fi
echo "$root"
