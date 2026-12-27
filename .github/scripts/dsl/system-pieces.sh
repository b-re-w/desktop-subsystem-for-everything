#!/usr/bin/env bash
# Makes the lists of the pieces of distributions' systems, by which DSL checks each piece that comes from
# the publisher's server.
#
#   system-pieces.sh <x86_64 or arm64> <folder for the lists> <folder for the images> <id>...
#
# The publisher signs the sums of its images. The signature is checked with the key that Ubuntu's own
# package ubuntu-keyring has of its cloud images, the image with the signed sum, and that sum with the
# one in subsystems/dsl/distros/squashfs. The list is made of this image and of no other.
set -euo pipefail

root="$(cd "$(dirname "$0")/../../.." && pwd)"
arch="$1" lists="$2" images="$3"
shift 3
key=/usr/share/keyrings/ubuntu-cloudimage-keyring.gpg
[[ -s "$key" ]] || { echo "system-pieces.sh: there is no $key (package ubuntu-keyring)" >&2; exit 1; }
mkdir -p "$lists" "$images"
(cd "$root/subsystems/dsl" && cargo build --release -p dsl-host-core --example pieces)

for id in "$@"; do
    read -r sum url < <(awk -v id="$id" -v arch="$arch" '$1 == id && $2 == arch { print $3, $5 }' \
        "$root/subsystems/dsl/distros/squashfs") || { echo "system-pieces.sh: no squashfs of $id for $arch" >&2; exit 1; }
    signed="$images/$id.sums" image="$images/$id.squashfs"
    curl -fsSL --retry 3 -o "$signed" "${url%/*}/SHA256SUMS"
    curl -fsSL --retry 3 -o "$signed.gpg" "${url%/*}/SHA256SUMS.gpg"
    gpgv --keyring "$key" "$signed.gpg" "$signed"
    grep -qxF "$sum *${url##*/}" "$signed" \
        || { echo "system-pieces.sh: the publisher signed another sum of ${url##*/}" >&2; exit 1; }
    curl -fL --retry 3 -o "$image" "$url"
    echo "$sum  $image" | sha256sum -c
    "$root/subsystems/dsl/target/release/examples/pieces" of "$image" "$lists/$id.pieces"
done
