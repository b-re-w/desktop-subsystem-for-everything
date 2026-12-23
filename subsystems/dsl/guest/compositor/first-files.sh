#!/usr/bin/env bash
# Puts the compositor into a folder, for the guest's first files:
#
#   first-files.sh <x86_64|arm64> <folder>
#
# It is a program of the distribution's own C library, because on a Linux host it uses the
# distribution's GPU driver, so it is built on Linux for the processor it is built on, on nothing
# newer than the oldest distribution DSL offers. The one library it needs that a server may not
# have, libxkbcommon (MIT), goes beside it.
set -euo pipefail

processor="${1:?usage: first-files.sh <x86_64|arm64> <folder>}"
folder="${2:?usage: first-files.sh <x86_64|arm64> <folder>}"
case "$processor" in
    x86_64) machine=x86_64 ;;
    arm64) machine=aarch64 ;;
    *)
        echo "the processor is x86_64 or arm64, not $processor" >&2
        exit 2
        ;;
esac
if [[ "$(uname -s)" != Linux || "$(uname -m)" != "$machine" ]]; then
    echo "the compositor is left out: it is built on Linux on $machine, so these first files show no windows" >&2
    exit 0
fi
workspace="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
target="$machine-unknown-linux-gnu"
variable="CARGO_TARGET_$(echo "$target" | tr 'a-z-' 'A-Z_')_RUSTFLAGS"
export "$variable=-Clink-arg=-Wl,-rpath,\$ORIGIN"
cargo build --quiet --release --manifest-path "$workspace/Cargo.toml" -p dsl-compositor --target "$target"
program="$workspace/target/$target/release/dsl-compositor"
install -m 755 "$program" "$folder/dsl-compositor"
library="$(ldd "$program" | awk '$1 == "libxkbcommon.so.0" { print $3 }')"
[[ -n "$library" ]] || { echo "libxkbcommon.so.0 is not on this computer" >&2; exit 1; }
install -m 755 "$library" "$folder/libxkbcommon.so.0"
