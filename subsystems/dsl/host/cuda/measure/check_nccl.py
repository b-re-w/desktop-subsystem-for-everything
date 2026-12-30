"""Whether GPUs work together by NCCL, and by which way, without PyTorch.

    python check_nccl.py

It starts processes of its own, as `torchrun` does, one for each part (rank) of a group. On a computer with
several GPUs each part has one of its own. With one GPU both parts share it, which NCCL allows when it is
asked to (NCCL_MULTI_RANK_GPU_ENABLE): the processes, the shared memory, the sockets and the kernels are then
the same as with two, and only the way from one GPU to another is not there to be seen.

It takes NCCL and the CUDA runtime of the packages nvidia-nccl-cu12 and nvidia-cuda-runtime-cu12 when they are
installed, and else those the system has by their names. DSL_CHECK_NCCL names another file as NCCL. Each check is a line that begins with `ok` or `WRONG`,
and each time one that begins with `time`. It ends with 0 when nothing is wrong.
"""

import ctypes
import importlib.metadata
import os
import re
import statistics
import subprocess
import sys
import threading
import time

FLOAT, SUM = 7, 0
TO_DEVICE, FROM_DEVICE = 1, 2
SIZES = (1, 1000, 1 << 18, 1 << 24)
TIMES = 20


class Id(ctypes.Structure):
    _fields_ = [("bytes", ctypes.c_char * 128)]


def library(package, name):
    try:
        files = importlib.metadata.files(package) or []
        name = next((str(file.locate()) for file in files if file.name == name), name)
    except importlib.metadata.PackageNotFoundError:
        pass
    return ctypes.CDLL(name)


class Calls:
    def __init__(self):
        self.cuda = library("nvidia-cuda-runtime-cu12", "libcudart.so.12")
        own = os.environ.get("DSL_CHECK_NCCL")
        self.nccl = ctypes.CDLL(own) if own else library("nvidia-nccl-cu12", "libnccl.so.2")
        self.cuda.cudaGetErrorString.restype = ctypes.c_char_p
        self.nccl.ncclGetErrorString.restype = ctypes.c_char_p

    def __getattr__(self, name):
        of = self.cuda if name.startswith("cuda") else self.nccl
        said = of.cudaGetErrorString if of is self.cuda else of.ncclGetErrorString

        def call(*given):
            result = getattr(of, name)(*given)
            if result:
                raise RuntimeError(f"{name}: error {result}, {said(result).decode()}")

        return call


def numbers(rank, count):
    """What part `rank` gives, small enough that a sum of floats is exact."""
    return (ctypes.c_float * count)(*((at % 1000) + rank for at in range(count)))


def alike(one, other):
    return bytes(one) == bytes(other)


def part(calls, rank, ranks, own, say):
    """One part of the group: it does each kind of work, and looks at what it got."""
    count = ctypes.c_int()
    calls.cudaGetDeviceCount(ctypes.byref(count))
    calls.cudaSetDevice(rank % count.value)
    group, stream = ctypes.c_void_p(), ctypes.c_void_p()
    calls.cudaStreamCreate(ctypes.byref(stream))
    calls.ncclCommInitRank(ctypes.byref(group), ranks, own, rank)
    most = SIZES[-1]
    given, got = ctypes.c_void_p(), ctypes.c_void_p()
    size = ctypes.c_size_t
    calls.cudaMalloc(ctypes.byref(given), size(most * 4))
    calls.cudaMalloc(ctypes.byref(got), size(most * 4))

    def read(length):
        here = (ctypes.c_float * length)()
        calls.cudaStreamSynchronize(stream)
        calls.cudaMemcpy(here, got, size(length * 4), FROM_DEVICE)
        return here

    def give(length):
        here = numbers(rank, length)
        calls.cudaMemcpy(given, here, size(length * 4), TO_DEVICE)

    for length in SIZES:
        give(length)
        calls.ncclAllReduce(given, got, size(length), FLOAT, SUM, group, stream)
        extra = sum(range(ranks))
        right = (ctypes.c_float * length)(*((at % 1000) * ranks + extra for at in range(length)))
        say(alike(read(length), right), f"the sum of {length} numbers of every part")
    length = 1000
    give(length)
    calls.ncclAllGather(given, got, size(length), FLOAT, group, stream)
    right = b"".join(bytes(numbers(one, length)) for one in range(ranks))
    say(bytes(read(length * ranks)) == right, "every part has what each gave")
    give(length)
    calls.ncclBroadcast(given, got, size(length), FLOAT, ranks - 1, group, stream)
    say(alike(read(length), numbers(ranks - 1, length)), "every part has what the last gave")
    whole = length * ranks
    give(whole)
    calls.ncclReduceScatter(given, got, size(length), FLOAT, SUM, group, stream)
    extra = sum(range(ranks))
    right = (ctypes.c_float * length)(*(((rank * length + at) % 1000) * ranks + extra for at in range(length)))
    say(alike(read(length), right), "each part has its piece of the sum")
    if ranks > 1:
        give(length)
        calls.ncclGroupStart()
        calls.ncclSend(given, size(length), FLOAT, (rank + 1) % ranks, group, stream)
        calls.ncclRecv(got, size(length), FLOAT, (rank - 1) % ranks, group, stream)
        calls.ncclGroupEnd()
        say(alike(read(length), numbers((rank - 1) % ranks, length)), "each part has what the one before it sent")
    for length in (1, most):
        took = []
        for _ in range(TIMES):
            calls.cudaStreamSynchronize(stream)
            begun = time.perf_counter()
            calls.ncclAllReduce(given, got, size(length), FLOAT, SUM, group, stream)
            calls.cudaStreamSynchronize(stream)
            took.append((time.perf_counter() - begun) * 1e6)
        if rank == 0:
            print(f"time a sum of {length} numbers: {statistics.median(took):.1f} us", flush=True)
    calls.ncclCommDestroy(group)
    calls.cudaFree(given)
    calls.cudaFree(got)


def told(rank):
    def say(good, what):
        print(f"{'ok' if good else 'WRONG'} {rank} {what}", flush=True)

    return say


def worker(rank, ranks, is_threads):
    """A process of the group. The first makes the name of the group and says it; the others are told it."""
    calls = Calls()
    own = Id()
    if rank == 0:
        calls.ncclGetUniqueId(ctypes.byref(own))
        print("id", bytes(own).hex(), flush=True)
    else:
        ctypes.memmove(ctypes.byref(own), bytes.fromhex(sys.stdin.readline().strip()), 128)
    if not is_threads:
        part(calls, rank, ranks, own, told(rank))
        return
    failed = []

    def one(at):
        try:
            part(calls, at, ranks, own, told(at))
        except Exception as why:  # noqa: BLE001: it is said below
            failed.append(why)

    threads = [threading.Thread(target=one, args=(at,)) for at in range(ranks)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    if failed:
        raise failed[0]


def group(what, ranks, more=None, is_threads=False):
    """Runs a group and says of it what its parts said. True when all of it was right."""
    environment = dict(os.environ, NCCL_MULTI_RANK_GPU_ENABLE="1", NCCL_DEBUG="INFO", NCCL_DEBUG_FILE="/dev/stderr")
    environment.update(more or {})
    kind = "threads" if is_threads else "process"
    begun = [sys.executable, os.path.abspath(__file__), kind]
    pipe = subprocess.PIPE
    count = 1 if is_threads else ranks
    parts = [
        subprocess.Popen(begun + [str(at), str(ranks)], stdin=pipe, stdout=pipe, stderr=pipe, text=True, env=environment)
        for at in range(count)
    ]
    lines, errors = [[] for _ in parts], [[] for _ in parts]

    def follow(stream, to):
        for line in stream:
            to.append(line.rstrip())
            if to is lines[0] and line.startswith("id "):
                for other in parts[1:]:
                    other.stdin.write(line[3:])
                    other.stdin.flush()

    readers = [threading.Thread(target=follow, args=pair) for pair in
               [(one.stdout, to) for one, to in zip(parts, lines)] + [(one.stderr, to) for one, to in zip(parts, errors)]]
    for reader in readers:
        reader.start()
    end = time.monotonic() + 180
    late = False
    for one in parts:
        try:
            one.wait(max(end - time.monotonic(), 1))
        except subprocess.TimeoutExpired:
            late = True
            one.kill()
    for reader in readers:
        reader.join()
    said = [line for one in lines for line in one]
    wrong = [line for line in said if line.startswith("WRONG")]
    ways = sorted(set(re.findall(r" via (\S+)", "\n".join(line for one in errors for line in one))))
    good = not (wrong or late or any(one.returncode for one in parts))
    checks = sum(line.startswith("ok ") for line in said)
    print("ok   " if good else "WRONG", f"{what} ({checks} checks, by {', '.join(ways) or 'no way between parts'})", flush=True)
    for line in said:
        if line.startswith("time "):
            print(f"time  {what}, {line[5:]}", flush=True)
    if not good:
        for at, one in enumerate(parts):
            print(f"    part {at} ended with {'nothing for 180 s' if late else one.returncode}")
            telling = [line for line in errors[at] if re.search("WARN|Error|error|DSL:", line)] or errors[at]
            for line in [line for line in lines[at] if line.startswith("WRONG")] + telling[-12:]:
                print(f"        {line}")
    return good


def main():
    if len(sys.argv) > 2:
        worker(int(sys.argv[2]), int(sys.argv[3]), sys.argv[1] == "threads")
        return 0
    probe = subprocess.run(
        [sys.executable, "-c", "import check_nccl, ctypes; c = check_nccl.Calls(); n = ctypes.c_int(); v = ctypes.c_int(); "
         "c.cudaGetDeviceCount(ctypes.byref(n)); c.ncclGetVersion(ctypes.byref(v)); print(n.value, v.value); "
         "print(next(line for line in open('/proc/self/maps') if '/libnccl.so' in line).split()[-1])"],
        cwd=os.path.dirname(os.path.abspath(__file__)), capture_output=True, text=True)
    if probe.returncode:
        print("WRONG NCCL and the GPU are there:", (probe.stderr.strip().splitlines() or ["?"])[-1])
        return 1
    gpus, version, file = probe.stdout.split()
    ranks = max(int(gpus), 2)
    print(f"{gpus} GPUs, NCCL {version} of {file}", flush=True)
    good = [
        group("one part alone", 1),
        group(f"{ranks} parts, each a process", ranks),
        group(f"{ranks} parts by shared memory", ranks, {"NCCL_P2P_DISABLE": "1"}),
        group(f"{ranks} parts by sockets", ranks, {"NCCL_P2P_DISABLE": "1", "NCCL_SHM_DISABLE": "1"}),
        group(f"{ranks} parts in one process", ranks, is_threads=True),
    ]
    return 0 if all(good) else 1


if __name__ == "__main__":
    sys.exit(main())
