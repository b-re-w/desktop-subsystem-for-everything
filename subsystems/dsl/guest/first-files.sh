#!/usr/bin/env bash
# Makes the archive of the guest's first files:
#
#   first-files.sh <archive> [x86_64|arm64]
#
# It holds dsl-init and the programs of DSL's parts. dsl-init is one static program for the
# processor, linked by Rust's own linker with the C library Rust ships, so it is made on any host.
# A part that has programs for the guest has guest/<part>/first-files.sh, which is given the
# processor and an empty folder and puts there what the guest sees as /dsl/<part>/.
set -euo pipefail

archive="${1:?usage: first-files.sh <archive> [x86_64|arm64]}"
processor="${2:-x86_64}"
case "$processor" in
    x86_64) target=x86_64-unknown-linux-musl ;;
    arm64) target=aarch64-unknown-linux-musl ;;
    *)
        echo "the processor is x86_64 or arm64, not $processor" >&2
        exit 2
        ;;
esac
guest="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
workspace="$(cd "$guest/.." && pwd)"
manifest="$workspace/Cargo.toml"

variable="CARGO_TARGET_$(echo "$target" | tr 'a-z-' 'A-Z_')"
export "${variable}_LINKER=rust-lld"
export "${variable}_RUSTFLAGS=-Clink-self-contained=yes -Ctarget-feature=+crt-static"
cargo build --quiet --release --manifest-path "$manifest" -p dsl-init --target "$target"

parts="$workspace/target/first-files-$processor"
rm -rf "$parts"
mkdir -p "$parts"
given=()
for script in "$guest"/*/first-files.sh; do
    [[ -e "$script" ]] || continue
    part="$(basename "$(dirname "$script")")"
    mkdir "$parts/$part"
    bash "$script" "$processor" "$parts/$part"
    given+=("$part=$parts/$part")
done
cargo run --quiet --manifest-path "$manifest" -p dsl-first-files -- \
    "$archive" "$workspace/target/$target/release/dsl-init" ${given[@]+"${given[@]}"}
echo "$archive"
