#!/usr/bin/env bash
# Fetches one distribution's pinned image into .scratch/dsl-distros/, checks its SHA-256
# against `pins`, and makes the disk DSL mounts from its user space, unchanged.
#
#   fetch.sh <id> [processor]     processor is x86_64 (the default) or arm64
#
# It prints the disk's path (system.erofs). An image whose sum differs is deleted and nothing is
# made of it. A tarball of the user space is taken as it is; from an ISO the live system's squashfs
# (casper/filesystem.squashfs) is, which is the user space the installer copies. It needs
# mkfs.erofs (erofs-utils 1.7 or later).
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

# The distribution's disk, which DSL's kernel mounts: an EROFS of the user space as it is. It is
# not compressed, and the end of each file is in a block of its own, so that the pages of a file
# in the guest are the host's own pages of this one. Nobody writes it: what changes is on a disk
# of the user's.
disk="$work/system.erofs"
if [[ ! -e "$disk" ]]; then
    plain=(-b4096 -Enoinline_data)
    case "$kind" in
        rootfs)
            # The owners, modes and links come from the tar itself, so nothing is unpacked and
            # no administrator is needed.
            xz -dc "$image" > "$work/root.tar"
            mkfs.erofs "${plain[@]}" --tar=f "$disk.part" "$work/root.tar" >&2
            rm -f "$work/root.tar"
            ;;
        iso)
            # Unpacking keeps the owners and the devices, so this one runs as root.
            root="$work/root"
            squash="$work/filesystem.squashfs"
            bsdtar -xOf "$image" casper/filesystem.squashfs > "$squash"
            rm -rf "$root"
            unsquashfs -d "$root" -xattrs "$squash" >&2
            rm -f "$squash"
            mkfs.erofs "${plain[@]}" "$disk.part" "$root" >&2
            rm -rf "$root"
            ;;
        *)
            echo "unknown kind $kind in pins" >&2
            exit 2
            ;;
    esac
    mv "$disk.part" "$disk"
fi
echo "$disk"
