#!/usr/bin/env bash
# The program of DSL's integration with the host that a distribution's units run:
#
#   first-files.sh <x86_64|arm64> <folder>
#
# guest/first-files.sh runs it, and has set how the program is linked: one static file.
set -euo pipefail

processor="${1:?usage: first-files.sh <x86_64|arm64> <folder>}"
folder="${2:?usage: first-files.sh <x86_64|arm64> <folder>}"
case "$processor" in
    x86_64) target=x86_64-unknown-linux-musl ;;
    arm64) target=aarch64-unknown-linux-musl ;;
    *)
        echo "the processor is x86_64 or arm64, not $processor" >&2
        exit 2
        ;;
esac
workspace="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cargo build --quiet --release --manifest-path "$workspace/Cargo.toml" -p dsl-integration \
    --target "$target"
cp "$workspace/target/$target/release/dsl-integration" "$folder/dsl-integration"
