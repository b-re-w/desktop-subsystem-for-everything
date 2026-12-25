#!/usr/bin/env bash
# last_fault.sh <seconds> <command> [argument...]: starts a kernel in a Windows process under the
# debugger, and says where it was when a fault ended it that no handler in the process took.
#
# Windows writes a fault on the stack of the thread that made it before it asks any handler. When
# it cannot, it ends the process, which then has no way to say anything. The debugger is told of
# such a fault all the same. The faults that the kernel's own handler takes go on to it.
#
# It says the fault and its address, the registers, what memory the instruction, the stack
# pointer and the address are in, what is on the stack, and the calls of every thread.
set -u
seconds=$1
program=$2
shift 2
debugger="/c/Program Files (x86)/Windows Kits/10/Debuggers/x64/cdb.exe"
if [ ! -x "$debugger" ]; then
  echo "::warning::this machine has no debugger, so nothing says where the kernel was"
  exit 1
fi

commands=$(mktemp)
# Each line after "g" is read once the process stops again: at a fault nobody took.
cat > "$commands" << 'END'
sxd *
sxd av
sxd ii
sxd dz
sxd gp
sxd sse
sxd sov
sxd eh
g
.echo == the fault
.lastevent
.exr -1
r
.echo == the memory of the instruction
!vprot @rip
.echo == the memory of the stack pointer, and of the pages below it
!vprot @rsp
!vprot @rsp-1000
!vprot @rsp-2000
.echo == the stack
dps @rsp L100
.echo == the instructions
u @rip L8
.echo == every thread
~*e .echo == thread; r rip, rsp; !vprot @rsp; k 20
q
END

export MSYS_NO_PATHCONV=1
timeout "$seconds" "$debugger" -hd -G -c "\$\$<$(cygpath -w "$commands")" \
  "$(cygpath -w "$program")" "$@" < /dev/null 2>&1 | tail -n 1500
rm -f "$commands"
