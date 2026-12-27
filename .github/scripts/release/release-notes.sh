#!/usr/bin/env bash
# The notes of a release of DSX.
#
#   release-notes.sh section <version> <changelog>
#       prints what the changelog says of <version>. It fails when the changelog has no such
#       section, an empty one, or one without the day of the release: that is still a draft.
#   release-notes.sh notes <version> <changelog> <folder>
#       prints the whole notes: that section, what each file in <folder> (assets.sh) is for, what
#       is not signed, how a newer version is installed, and where the sources are. Only the files
#       that are in <folder> are named.
set -euo pipefail

die() {
    echo "release-notes.sh: $*" >&2
    exit 1
}

usage="usage: release-notes.sh section <version> <changelog> | notes <version> <changelog> <folder>"
command="${1:-}"
version="${2:-}"
changelog="${3:-}"
folder="${4:-}"
case "$command:$#" in
    section:3 | notes:4) ;;
    *) die "$usage" ;;
esac
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "\"$version\" is no version of a release"
[[ -f "$changelog" ]] || die "there is no $changelog"

section() {
    local text
    text="$(awk -v title="## v$version " '
        { sub(/\r$/, "") }
        /^## / { on = index($0, title) == 1; if (on) { print; next } }
        on { print }
    ' "$changelog")"
    [[ -n "$text" ]] || die "$changelog says nothing of version $version"
    [[ "$(head -n 1 <<< "$text")" =~ ^"## v$version ("[0-9]{4}-[0-9]{2}-[0-9]{2}")"$ ]] \
        || die "the section of version $version is a draft: its title is \"$(head -n 1 <<< "$text")\", not \"## v$version (<year>-<month>-<day>)\""
    text="$(tail -n +2 <<< "$text")"
    [[ -n "${text//[[:space:]]/}" ]] || die "$changelog has an empty section for version $version"
    # Without the empty lines before it; the end has none, as $() took them.
    sed '/./,$!d' <<< "$text"
}

told="$(section)"
printf '%s\n' "$told"
[[ "$command" == notes ]] || exit 0

[[ -d "$folder" ]] || die "there is no folder $folder"
begin="DSL-v$version"
row() { [[ ! -f "$folder/$1" ]] || echo "| **$1** | $2 |"; }
rows="$(
    row "$begin-win-x64-setup.exe" "Windows 11 or 10 on x64. Run it."
    row "$begin-win-arm64-setup.exe" "Windows 11 on ARM64. Run it."
    row "$begin-linux-x64.deb" "Debian and Ubuntu on x86_64: \`sudo apt install ./$begin-linux-x64.deb\`"
    row "$begin-linux-x64.rpm" "Fedora and openSUSE on x86_64: \`sudo dnf install ./$begin-linux-x64.rpm\`"
    row "$begin-linux-arm64.deb" "Debian and Ubuntu on ARM64: \`sudo apt install ./$begin-linux-arm64.deb\`"
    row "$begin-linux-arm64.rpm" "Fedora and openSUSE on ARM64: \`sudo dnf install ./$begin-linux-arm64.rpm\`"
    row "$begin-macos-arm64.pkg" "macOS 13 or later on Apple silicon. Open it."
)"
[[ -n "$rows" ]] || die "$folder has no installer of version $version"
cat <<END

## Install

| File | For |
| --- | --- |
$rows

Then \`dsl install\` downloads Ubuntu Server from its publisher, and \`dsl shell\` opens it.

**These files are not signed.** Your system says that it does not know their publisher. Compare a
file's SHA-256 with SHA256SUMS.txt before you open it.

**This version does not update itself.** \`dsl update\` and the settings app say that this build
names no list of releases. Install a later version from its release: your distributions stay.

## Sources

DSX is under the Apache License 2.0. Every package has the licences of all that is in it, and
NOTICE.txt says what that is. The sources that their licences ask for are here:

END
for file in "$folder/$begin-kernel-source-"*; do
    [[ ! -f "$file" ]] || echo "- **$(basename "$file")**: the guest's Linux kernel (GPL 2.0), with how to build it."
done
for file in "$folder/$begin-glibc-source-"*; do
    [[ ! -f "$file" ]] || echo "- **$(basename "$file")**: the GNU C Library inside \`dsl-process\` of the Linux packages (LGPL 2.1)."
done
if [[ -f "$folder/$begin-win-x64-setup.exe" || -f "$folder/$begin-win-arm64-setup.exe" ]]; then
    pin="$(dirname "${BASH_SOURCE[0]}")/../../../subsystems/dsl/host/packaging/windows/winfsp.json"
    release="$(sed -n 's/.*"release": *"\([^"]*\)".*/\1/p' "$pin")"
    [[ -n "$release" ]] || die "$pin names no release of WinFsp"
    cat <<END

setup.exe also installs [WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos](https://github.com/winfsp/winfsp),
unchanged and under its own licence. Its source is [here](https://github.com/winfsp/winfsp/tree/$release).
END
fi
cat <<'END'

Linux is the registered trademark of Linus Torvalds in the U.S. and other countries. Microsoft and
Windows are trademarks of the Microsoft group of companies. macOS is a trademark of Apple Inc.,
registered in the U.S. and other countries. Ubuntu is a registered trademark of Canonical Ltd. DSX
is not affiliated with, endorsed by or sponsored by any of them.
END
