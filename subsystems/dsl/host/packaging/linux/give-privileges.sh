#!/usr/bin/env bash
# Gives DSL's installed programs the privileges they need of the host, once, as the last step of
# an installation on Linux. DSL then runs as the user's own programs, and never asks for the
# administrator again.
#
#   give-privileges.sh [<folder of the programs>]    run by the host's administrator
#
# Only one program is given any. dsx-process-guard keeps a distribution from the host's own
# services, without which it gets no network, and Linux lets a program do that with CAP_NET_ADMIN
# and CAP_BPF. Any user may run it, for a control group of their own alone.
#
# A package runs this after it put the files in place (`postinst`, `%post`), as an archive keeps
# no capabilities. The program has to be the administrator's, or its owner could replace it.
set -euo pipefail

folder="${1:-/usr/lib/dsl/bin}"
program="$folder/dsx-process-guard"
chown root:root "$program"
chmod 0755 "$program"
setcap cap_net_admin,cap_bpf=ep "$program"
