#!/bin/sh
# What a package of DSL does to the users of the computer around its files, on Linux and macOS.
# The package runs it as the administrator:
#
#   every-user.sh stop     no DSL starts from now on, and each user's distributions are shut down
#   every-user.sh leave    after stop, before a removal: takes the apps' entries and DSL's own
#                          files from each user, and leaves the distributions
#   every-user.sh go-on    DSL may start again
#
# DSL runs as its users, so everything here that touches a user's files runs as that user too: a
# link in a user's folder leads nowhere the user could not go.
set -u

programs="$(cd "$(dirname "$0")/../bin" && pwd)"
# The programs look for this file before they start anything (updating.native.rs).
held=/var/run/dsl-updating
# systemd in a distribution has 90 seconds for its services; the host adds what the disks need.
shutdown=100

# as <user> <command>...: runs the command as that user, in the user's session if there is one.
as() {
    user="$1"; shift
    id="$(id -u "$user")" || return 1
    if [ "$(uname)" = Darwin ]; then
        home="$(dscl . -read "/Users/$user" NFSHomeDirectory | sed 's/^NFSHomeDirectory: *//')"
        /bin/launchctl asuser "$id" /usr/bin/sudo -u "$user" /usr/bin/env HOME="$home" "$@"
    else
        home="$(getent passwd "$user" | cut -d: -f6)"
        runuser -u "$user" -- env HOME="$home" XDG_RUNTIME_DIR="/run/user/$id" \
            DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$id/bus" "$@"
    fi
}

# Every service of DSL's that runs from this folder, as "<process> <user>".
services() {
    if [ "$(uname)" = Darwin ]; then
        ps -axo pid=,user=,comm= | awk -v program="$programs/dsl-hostd" \
            '{ pid = $1; user = $2; $1 = $2 = ""; sub(/^ */, ""); if ($0 == program) print pid, user }'
    else
        for process in /proc/[0-9]*; do
            program="$(readlink "$process/exe" 2>/dev/null)" || continue
            case "$program" in
                "$programs/dsl-hostd" | "$programs/dsl-hostd (deleted)")
                    echo "${process#/proc/} $(stat -c %U "$process")" ;;
            esac
        done
    fi
}

# The state a service was started with: what follows --state in its arguments.
state_of() {
    if [ "$(uname)" = Darwin ]; then
        ps -o args= -ww -p "$1" | sed -n 's/.* --state \(.*\) --tell .*/\1/p'
    else
        tr '\0' '\n' < "/proc/$1/cmdline" | sed -n '/^--state$/{n;p;}'
    fi
}

# What ends all of a service's distributions: a service that is told which one to start with is of
# a DSL whose `dsl stop` ends one. Before that it ended all of them, and knew no `--all`.
stop_words() {
    if [ "$(uname)" = Darwin ]; then
        ps -o args= -ww -p "$1" | grep -q ' --tell .* --start '
    else
        tr '\0' '\n' < "/proc/$1/cmdline" | grep -qx -e --start
    fi && echo "stop --all" || echo stop
}

stop() {
    : > "$held"
    services | while read -r process user; do
        state="$(state_of "$process")"
        [ -n "$state" ] || continue
        words="$(stop_words "$process")"
        # It ends once the distributions are shut down and the service is gone. macOS has no
        # `timeout`, so a second process ends the wait there as well.
        # shellcheck disable=SC2086 # Two words when there are two.
        as "$user" "$programs/dsl" --state "$state" $words < /dev/null &
        asked=$!
        ( sleep "$shutdown" & pause=$!; trap 'kill "$pause" 2>/dev/null; exit' TERM; wait "$pause"
          kill "$asked" 2>/dev/null ) &
        limit=$!
        if ! wait "$asked"; then
            echo "DSL of $user did not shut down in $shutdown seconds, and is ended" >&2
            # Its kernel powers the guest off by itself when the service is gone.
            kill -KILL "$process" 2>/dev/null
        fi
        kill "$limit" 2>/dev/null
        wait "$limit" 2>/dev/null
    done
}

# Every person with a home on the computer.
people() {
    if [ "$(uname)" = Darwin ]; then
        dscl . -list /Users UniqueID | awk '$2 >= 500 { print $1 }'
    else
        getent passwd | awk -F: '$3 == 0 || ($3 >= 1000 && $3 < 65534) { print $1 }'
    fi
}

leave() {
    people | while read -r user; do
        # It does nothing for a user without DSL's state.
        as "$user" "$programs/dsl-hostd" --leave < /dev/null ||
            echo "something of DSL's is left in the home of $user" >&2
    done
}

case "${1:-}" in
    stop) stop ;;
    leave) leave ;;
    go-on) rm -f "$held" ;;
    *) echo "usage: every-user.sh stop | leave | go-on" >&2; exit 2 ;;
esac
# A package goes on with the other users whatever one user's DSL said.
exit 0
