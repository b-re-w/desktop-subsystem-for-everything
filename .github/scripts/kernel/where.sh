#!/usr/bin/env bash
# where.sh <seconds> <command> [argument...]: `timeout` for a test on Linux. One that is still running
# after that many seconds says where each of its processes is before it is stopped, and this ends with
# 124 as `timeout` does. The command may move itself to a control group that has no memory left: what is
# asked here is asked from outside of it.
#
# For each process of the command's program: how it was started, its state, its memory, what the host
# counts for it when no memory is left, and for each thread its name and the host's calls it waits in.
set -u
seconds=$1
shift

# A command in the background reads nothing unless it is given what this reads.
"$@" <&0 &
child=$!
sleep "$seconds" &
timer=$!
wait -n "$child" "$timer"
ended=$?
if ! kill -0 "$child" 2> /dev/null; then
  kill "$timer" 2> /dev/null
  exit "$ended"
fi

echo "still running after $seconds seconds"
program=$(readlink "/proc/$child/exe")
for process in /proc/[0-9]*; do
  [ "$(readlink "$process/exe" 2> /dev/null)" = "$program" ] || continue
  echo "== process ${process#/proc/}: $(tr '\0' ' ' < "$process/cmdline")"
  grep -E '^(State|PPid|TracerPid|VmRSS|VmPTE|SigPnd|ShdPnd):' "$process/status"
  echo "score $(cat "$process/oom_score"), of which $(cat "$process/oom_score_adj") is said of it"
  cat "$process/cgroup"
  for thread in "$process"/task/*; do
    echo "-- thread ${thread##*/}: $(cat "$thread/comm")"
    sudo -n cat "$thread/stack"
  done
done 2>&1
kill -KILL "$child"
for _ in 1 2 3 4 5; do
  kill -0 "$child" 2> /dev/null || break
  sleep 1
done
exit 124
