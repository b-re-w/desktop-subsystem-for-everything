#!/usr/bin/env bash
# Makes the libraries that programs of the guest find CUDA and NVML by on a Windows host:
#
#   libraries.sh <x86_64|arm64> <empty folder>
#
# They go into the folder `cuda` beside dsl-hostd, which shows it to the guest where the host has
# NVIDIA's driver. They are not in the first files, which every host has in memory.
#
# A program loads them into its own process, so they are linked with the C library of the
# distributions. Where the compiler's own is newer than the oldest distribution's, a library
# could ask for more than is there: that is looked at here, and is an error.
set -euo pipefail

processor="${1:?usage: libraries.sh <x86_64|arm64> <empty folder>}"
folder="${2:?usage: libraries.sh <x86_64|arm64> <empty folder>}"
mkdir -p "$folder"
case "$processor" in
    x86_64) target=x86_64-unknown-linux-gnu ;;
    arm64) target=aarch64-unknown-linux-gnu ;;
    *)
        echo "the processor is x86_64 or arm64, not $processor" >&2
        exit 2
        ;;
esac
# The C library of the oldest distribution DSL offers, Ubuntu 24.04.
oldest=2.39
workspace="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

CARGO_PROFILE_RELEASE_STRIP=symbols \
    cargo build --quiet --release --manifest-path "$workspace/Cargo.toml" --target "$target" \
    -p dsl-guest-cuda -p dsl-guest-nvml
built="$workspace/target/$target/release"
cp "$built/libcuda.so" "$folder/libcuda.so.1"
cp "$built/libnvidia_ml.so" "$folder/libnvidia-ml.so.1"
for library in "$folder"/*; do
    asked="$(grep -aoE 'GLIBC_2\.[0-9]+' "$library" | sed 's/GLIBC_//' | sort -uV | tail -n 1)"
    if [ "$(printf '%s\n' "$asked" "$oldest" | sort -V | tail -n 1)" != "$oldest" ]; then
        echo "$(basename "$library") needs glibc $asked, and a distribution has $oldest" >&2
        exit 1
    fi
done
