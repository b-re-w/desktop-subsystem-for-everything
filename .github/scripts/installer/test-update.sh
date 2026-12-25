#!/usr/bin/env bash
# The list of releases that the Installer test has DSL update itself from. Its key is made for one
# job, signs one list and is gone with it: it has nothing to do with the keys of real releases.
#
#   test-update.sh key <folder>
#       makes the key in <folder>, and gives the build of DSL what it has to know: whose lists it
#       takes, and where the computer of the test has them.
#   test-update.sh list <folder> <version> <kind> <setup file>
#       writes the list and its signature beside the setup file.
#
# A test copies the setup file and its list to where that build looks for them.
set -euo pipefail

usage="usage: test-update.sh key <folder> | list <folder> <version> <kind> <setup file>"
if [ "$RUNNER_OS" = Windows ]; then place=C:/dsl-update/; else place=/tmp/dsl-update/; fi
# macOS has an openssl of its own that does not know these keys.
[ "$RUNNER_OS" != macOS ] || PATH="$(brew --prefix openssl@3)/bin:$PATH"
hex() { od -An -v -tx1 | tr -d ' \n'; }

case "${1:?$usage}" in
    key)
        mkdir -p "${2:?$usage}"
        openssl genpkey -algorithm ed25519 -out "$2/key.pem"
        # The key itself is the end of what the format wraps it in.
        public="$(openssl pkey -in "$2/key.pem" -pubout -outform DER | tail -c 32 | hex)"
        {
            echo "DSL_UPDATE_KEYS=$public"
            echo "DSL_UPDATE_LISTS=$place"
        } >> "$GITHUB_ENV" ;;
    list)
        file="${5:?$usage}"
        list="$(dirname "$file")/program-prerelease-$4.json"
        printf '{"format":1,"version":"%s","setup":{"url":"%s","size":%s,"sha256":"%s"}}\n' \
            "$3" "$place$(basename "$file")" "$(wc -c < "$file" | tr -d ' ')" "$(openssl dgst -sha256 -r "$file" | cut -d' ' -f1)" > "$list"
        openssl pkeyutl -sign -rawin -inkey "$2/key.pem" -in "$list" | hex > "$list.sig"
        cat "$list" ;;
    *) echo "$usage" >&2; exit 2 ;;
esac
