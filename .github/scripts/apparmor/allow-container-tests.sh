#!/usr/bin/env bash
# Lets programs built here make the container's user namespace on a runner whose AppArmor keeps
# programs without a profile from making one (Ubuntu 23.10 and later). It loads the profile DSL's
# Linux package installs, attached to these programs instead, so they run under what users'
# computers have. Turning the restriction off instead would test something no user has.
#
#   allow-container-tests.sh <folder>
#
# The programs are the kernel's process (dsl-kernel, and dsx-process-kernel, which the core tests
# itself with) and the tests of the container
# (contain_linux and those it begins the name of, crash, and dsx_process, the package's own) in that
# folder and below it.
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: allow-container-tests.sh <folder>" >&2
    exit 2
fi
# Without AppArmor nothing restricts user namespaces this way, and there is nothing to load.
if [[ ! -d /sys/kernel/security/apparmor ]]; then
    echo "AppArmor is not running: no profile to load"
    exit 0
fi
root="$(cd "$(dirname "$0")/../../.." && pwd)"
folder="$(mkdir -p "$1" && cd "$1" && pwd)"
installed='/usr/lib/dsl/bin/dsl-kernel'
name="dsl-container-tests"
programs="$folder/{,**/}{dsl-kernel,dsx-process-kernel,contain_linux*-*,crash-*,dsx_process-*}"
profile="$(sed -e "s|^profile dsl-container $installed |profile $name $programs |" \
    -e "s|<local/dsl-container>|<local/$name>|" \
    "$root/subsystems/dsl/host/packaging/apparmor/dsl-container")"
if ! grep -Fq "profile $name $programs flags=(unconfined)" <<<"$profile"; then
    echo "the package's profile no longer names $installed as this script expects:" >&2
    echo "$profile" >&2
    exit 1
fi
printf '%s\n' "$profile" | sudo tee "/etc/apparmor.d/$name" >/dev/null
sudo apparmor_parser -r -W "/etc/apparmor.d/$name"
echo "loaded the container's profile for $programs"
