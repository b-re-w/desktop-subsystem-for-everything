#!/usr/bin/env bash
# Builds DSL's kernel: the core's kernel (dsx/kernel/linux/) with the options of dsl.config on
# top. Everything the core's build.sh takes (the stage, DSX_KERNEL_ARCH, DSX_KERNEL_SRC) is
# passed on; its output goes to its own folder, apart from DSA's kernel.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
revision="$(grep -v '^#' "$repo/dsx/kernel/linux/revision" | tr -d '[:space:]')"
case "${DSX_KERNEL_ARCH:-x86_64}" in
    x86_64) default_out="$repo/.scratch/kernel-dsl/$revision/out" ;;
    arm64) default_out="$repo/.scratch/kernel-dsl/$revision/out-arm64" ;;
    *) default_out="$repo/.scratch/kernel-dsl/$revision/out-$DSX_KERNEL_ARCH" ;;
esac
export DSX_KERNEL_OUT="${DSX_KERNEL_OUT:-$default_out}"
export DSX_KERNEL_CONFIG="$here/dsl.config"
exec "$repo/dsx/kernel/linux/build.sh" "$@"
