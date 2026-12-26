#!/bin/sh
# Installs the package of a newer DSL, which `dsl update` downloaded, as the administrator:
#
#   install-update.sh <package> <SHA-256>
#
# The package is in a folder of a user's, who could change it after it was checked. So it is copied
# to where only the administrator writes, and the copy is installed only with the SHA-256 of the
# list that the project signed.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin

install_update() {
    folder="$(mktemp -d)"
    trap 'rm -rf "$folder"' EXIT
    case "$1" in
        *.deb) copy="$folder/dsl.deb" ;;
        *.rpm) copy="$folder/dsl.rpm" ;;
        *.pkg) copy="$folder/dsl.pkg" ;;
        *) echo "$1 is not a package" >&2; exit 2 ;;
    esac
    cat < "$1" > "$copy"
    if [ "$(uname)" = Darwin ]; then
        sum="$(shasum -a 256 "$copy")"
    else
        sum="$(sha256sum "$copy")"
    fi
    if [ "${sum%% *}" != "$2" ]; then
        echo "$1 is not the package that the project published" >&2
        exit 1
    fi
    # The user that apt reads packages as.
    chmod 0755 "$folder"
    chmod 0644 "$copy"
    case "$copy" in
        *.pkg) installer -pkg "$copy" -target / ;;
        *.deb) DEBIAN_FRONTEND=noninteractive apt-get install -y "$copy" ;;
        *)
            if command -v dnf >/dev/null; then
                dnf install -y "$copy"
            elif command -v zypper >/dev/null; then
                # The signature of the list, which names the package's sum, stands for the package's.
                zypper --non-interactive install --allow-unsigned-rpm "$copy"
            else
                rpm -U "$copy"
            fi ;;
    esac
}

if [ $# -ne 2 ]; then
    echo "usage: install-update.sh <package> <SHA-256>" >&2
    exit 2
fi
# On one line with its end: the package replaces this file meanwhile.
install_update "$1" "$2"; exit
