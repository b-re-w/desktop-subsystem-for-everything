#!/bin/sh
# Removes DSL from this Mac, for every user. Their distributions stay, in
# ~/Library/Application Support/DSL; `dsl remove <name>` deletes one before.
#
#   sudo /usr/local/lib/dsl/packaging/uninstall.sh
set -eu

if [ "$(id -u)" -ne 0 ]; then
    echo "run it as the administrator: sudo $0" >&2
    exit 1
fi
/usr/local/lib/dsl/packaging/every-user.sh stop
/usr/local/lib/dsl/packaging/every-user.sh leave
pkgutil --forget org.thisisthepy.dsl >/dev/null || true
made="$(cat /usr/local/lib/dsl/packaging/made-folders 2>/dev/null || true)"
rm -f /usr/local/bin/dsl "/Applications/DSX Settings.app"
rm -rf /usr/local/share/doc/dsl /usr/local/lib/dsl
# The folders the package made, the inner ones first. One that something else is in by now stays.
for folder in $made; do
    rmdir "$folder" 2>/dev/null || true
done
rm -f /var/run/dsl-updating
echo "DSL is removed"
