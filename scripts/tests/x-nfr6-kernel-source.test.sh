#!/usr/bin/env bash
# x_nfr6: a release has the whole source of the kernel in its packages: what was fetched as it was,
# what the project adds and builds it with, and the configuration (.github/scripts/kernel/source-bundle.sh).
# Tried on a small repository and a small kernel made here.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
fail() { echo "x-nfr6-kernel-source.test.sh: $*" >&2; exit 1; }
commit() {
    git -C "$1" init -q
    git -C "$1" add -A
    git -C "$1" -c user.name=test -c user.email=test@example.invalid commit -q -m "$2"
}

mkdir -p "$work/src/arch" "$work/repo/.github/scripts/kernel" "$work/repo/dsx/kernel/linux/arch/hosted" \
    "$work/repo/subsystems/dsl/kernel"
echo "the makefile" > "$work/src/Makefile"
commit "$work/src" kernel 2> /dev/null
revision="$(git -C "$work/src" rev-parse HEAD)"
printf '# the revision\n%s\n' "$revision" > "$work/repo/dsx/kernel/linux/revision"
cp "$root/.github/scripts/kernel/source-bundle.sh" "$work/repo/.github/scripts/kernel/"
echo "the architecture" > "$work/repo/dsx/kernel/linux/arch/hosted/Kconfig"
echo "the script" > "$work/repo/dsx/kernel/linux/build.sh"
echo "the options" > "$work/repo/subsystems/dsl/kernel/dsl.config"
echo "the licence" > "$work/repo/LICENSE"
commit "$work/repo" project 2> /dev/null
# What a build leaves in the source, and a patch in it.
echo "patched" > "$work/src/Makefile"
echo "an object" > "$work/src/arch/made.o"
echo CONFIG_ONE=y > "$work/config"

bundle() { DSX_KERNEL_SRC="$work/src" bash "$work/repo/.github/scripts/kernel/source-bundle.sh" "$@"; }
bundle arm64-macos "$work/config" "$work/made/kernel-source.tar.gz" > /dev/null
mkdir "$work/open"
tar -xzf "$work/made/kernel-source.tar.gz" -C "$work/open"
[[ "$(cat "$work/open/linux/Makefile")" == "the makefile" ]] || fail "the kernel's source is not as it was fetched"
[[ ! -e "$work/open/linux/arch/made.o" ]] || fail "what the build made is in the source"
for file in dsx/kernel/linux/{revision,build.sh,arch/hosted/Kconfig} subsystems/dsl/kernel/dsl.config LICENSE; do
    [[ -s "$work/open/$file" ]] || fail "the source is without $file"
done
[[ "$(cat "$work/open/config")" == CONFIG_ONE=y ]] || fail "the configuration is not the one of the build"
grep -q "$revision" "$work/open/README" || fail "README does not say which kernel it is"
grep -q "DSX_KERNEL_HOST=macos" "$work/open/README" || fail "README does not say how the kernel for macOS is built"
# A pointer to the project's own requirements would say nothing to who reads it.
if grep -qE '(X-)?N?FR-[0-9]' "$work/open/README"; then fail "README cites a requirement"; fi

if bundle x86_64 "$work/none" "$work/other.tar.gz" 2> /dev/null; then fail "a source without its configuration was made"; fi
echo later > "$work/src/later"
commit "$work/src" later 2> /dev/null
if bundle x86_64 "$work/config" "$work/other.tar.gz" 2> /dev/null; then fail "another kernel's source was taken"; fi
echo "ok    x_nfr6_a_release_has_the_whole_source_of_its_kernels"
