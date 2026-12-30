#!/usr/bin/env bash
# Makes the library by which several GPUs work together, NCCL, on this subsystem's CUDA runtime:
#
#   build.sh <x86_64|arm64> <empty folder>
#
# NCCL is a program of the guest's alone: its processes, sockets and shared memory are those of the guest's
# kernel, and only what it calls of CUDA goes to the host. NVIDIA publishes its source under the Apache
# License 2.0 (LICENSE.txt goes beside the library). The library that NVIDIA publishes has a CUDA runtime
# inside it, which only works with NVIDIA's own driver library. Its makefile can also link it with the
# runtime as a library of its own (CUDARTLIB=cudart), and that is all that is another here. A program made
# with CUDA 13 takes the same one: a stream, an event and an address are the driver's, whichever runtime made
# them.
#
# make.sh does the work in a container of Ubuntu 22.04, so that the library works with the C library of the
# images that programs of CUDA are published as. It needs Docker and the internet.
#
# NVIDIA's compiler is fetched from NVIDIA under the CUDA Toolkit's licence
# (https://docs.nvidia.com/cuda/eula). It is only ever in the folder WORK, a new one otherwise, which this
# empties at the end, however the build went: nothing of it is kept or handed on.
#
# JOBS says how many processors it takes, all of them otherwise. Beside the library the folder gets the licences
# and nccl-asked.txt, what it calls of the runtime. When this subsystem's runtime lacks one of these they are in
# nccl-missing.txt, and the end is 3.
set -euo pipefail

processor="${1:?usage: build.sh <x86_64|arm64> <empty folder>}"
folder="${2:?usage: build.sh <x86_64|arm64> <empty folder>}"
case "$processor" in
    x86_64) machine=x86_64 ;;
    arm64) machine=aarch64 ;;
    *)
        echo "the processor is x86_64 or arm64, not $processor" >&2
        exit 2
        ;;
esac
if [[ "$(uname -s)" != Linux || "$(uname -m)" != "$machine" ]]; then
    echo "NCCL is built on Linux on $machine" >&2
    exit 1
fi
image=ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f
own="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$folder"
folder="$(cd "$folder" && pwd)"
work="${WORK:-$(mktemp -d)}"
mkdir -p "$work"
if [ -n "$(ls -A "$work")" ]; then
    echo "$work is not empty" >&2
    exit 1
fi
jobs="${JOBS:-$(nproc)}"
# As the container's root, who made what is in it.
empty() { docker run --rm --volume "$work:/work" "$image" find /work -mindepth 1 -delete; }
trap empty EXIT
ended=0
docker run --rm --cpus "$jobs" --cpu-shares 64 --volume "$own:/own:ro" --volume "$own/../calls:/calls:ro" \
    --volume "$work:/work" --volume "$folder:/made" "$image" \
    bash /own/make.sh "$machine" "$jobs" "$(id -u):$(id -g)" || ended=$?
ls -l "$folder"
exit "$ended"
