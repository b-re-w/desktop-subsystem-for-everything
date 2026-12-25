#!/usr/bin/env bash
# Builds the host's programs of a DSL package for this Linux or macOS computer, and puts them in a
# folder of their own.
#
#   build-programs.sh <version> <folder>
set -euo pipefail

export DSL_VERSION="${1:?usage: build-programs.sh <version> <folder>}"
folder="$(mkdir -p "${2:?usage: build-programs.sh <version> <folder>}" && cd "$2" && pwd)"
root="$(cd "$(dirname "$0")/../../.." && pwd)"

cd "$root/subsystems/dsl"
cargo build --release -p dsl-host-core --bins
cargo build --release -p dsl-host-kernel --bin dsl-kernel
# On Linux a guest's process has the C library inside it.
static=()
[[ "$(uname)" != Linux ]] || static=(-- -C target-feature=+crt-static)
cargo rustc --release -p dsl-host-kernel --bin dsl-process ${static[@]+"${static[@]}"}
cp target/release/{dsl,dsl-hostd,dsl-open,dsl-kernel,dsl-process} "$folder"
if [[ "$(uname)" = Linux ]]; then
    (cd "$root/dsx" && cargo build --release -p dsx-process --bin dsx-process-guard)
    cp "$root/dsx/target/release/dsx-process-guard" "$folder"
fi
