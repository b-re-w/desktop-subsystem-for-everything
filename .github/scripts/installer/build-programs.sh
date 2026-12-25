#!/usr/bin/env bash
# Builds the host's programs of a DSL package for this Linux or macOS computer, and puts them in a
# folder of their own.
#
#   build-programs.sh <version> <folder> [<dsl-process>]
#
# dsl-process is built too, unless it is named: on a Linux too old for it (build-guest-process.sh)
# it comes from a newer one.
set -euo pipefail

export DSL_VERSION="${1:?usage: build-programs.sh <version> <folder> [<dsl-process>]}"
folder="$(mkdir -p "${2:?usage: build-programs.sh <version> <folder> [<dsl-process>]}" && cd "$2" && pwd)"
root="$(cd "$(dirname "$0")/../../.." && pwd)"

if [[ -n "${3:-}" ]]; then
    install -m 0755 "$3" "$folder/dsl-process"
else
    bash "$root/.github/scripts/installer/build-guest-process.sh" "$DSL_VERSION" "$folder/dsl-process"
fi
cd "$root/subsystems/dsl"
cargo build --release -p dsl-host-core --bins
cargo build --release -p dsl-host-kernel --bin dsl-kernel
cp target/release/{dsl,dsl-hostd,dsl-open,dsl-kernel} "$folder"
if [[ "$(uname)" = Linux ]]; then
    (cd "$root/dsx" && cargo build --release -p dsx-process --bin dsx-process-guard)
    cp "$root/dsx/target/release/dsx-process-guard" "$folder"
fi
