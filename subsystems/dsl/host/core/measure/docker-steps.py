"""Where the time of a container goes, step by step, in a distribution of DSL's and in one of WSL2's alike.

    python3 docker-steps.py [how many times each step]

docker.sh says what Docker costs, and this where it goes. It runs as root where Docker runs and has the image busybox,
and needs nothing but Python and Docker. Every number is the median, in microseconds where it says nothing else.

- "program" is a program by itself: how long it took, its processor time, the pages it had to be brought (faults),
  and how often it was off its processor. What it costs to start and to end one is in each of them.
- "kernel" is one call that a container needs, made by this program, so no program is started for it.
- "run" is `docker run` as the kernel's trace has it: how long each program was there, how long it took until it made
  its first thread or process (its loading), and how long none of them was there, when the daemons worked alone.
- "calls" is how many calls the client and the daemons make for one container (with strace, whose time is not told).
"""

import ctypes
import os
import re
import socket
import statistics
import struct
import subprocess
import sys
import time

LIBC = ctypes.CDLL(None, use_errno=True)
RUN = ["docker", "run", "--rm", "busybox", "/bin/true"]
TRACE = "/sys/kernel/tracing"
EVENTS = ("task/task_newtask", "sched/sched_process_exec", "sched/sched_process_exit")
NEW = {"mounts": 0x20000, "cgroups": 0x2000000, "names": 0x4000000, "System V objects": 0x8000000, "network": 0x40000000}


def checked(result, what):
    if result < 0:
        number = ctypes.get_errno()
        raise OSError(number, f"{what}: {os.strerror(number)}")
    return result


def mount(source, target, kind, flags=0, data=""):
    at = [value.encode() if value else None for value in (source, target, kind)]
    checked(LIBC.mount(*at, ctypes.c_ulong(flags), data.encode()), f"mount {kind or source}")


def unmount(target):
    checked(LIBC.umount2(target.encode(), 0), f"umount {target}")


def microseconds(does):
    begun = time.perf_counter_ns()
    does()
    return (time.perf_counter_ns() - begun) / 1000


def say(kind, name, *values):
    print(f"steps: {kind}: {name}: " + ", ".join(values), flush=True)


def middle(values):
    return round(statistics.median(values))


# Programs


def one_program(command):
    none = os.open("/dev/null", os.O_RDWR)
    actions = [(os.POSIX_SPAWN_DUP2, none, at) for at in range(3)]
    begun = time.perf_counter_ns()
    number = os.posix_spawnp(command[0], command, os.environ, file_actions=actions)
    _, status, used = os.wait4(number, 0)
    took = (time.perf_counter_ns() - begun) / 1000
    os.close(none)
    if status:
        raise OSError(f"{command} ended with {status:#x}")
    return (
        took,
        used.ru_utime * 1e6,
        used.ru_stime * 1e6,
        used.ru_minflt,
        used.ru_majflt,
        used.ru_nvcsw,
        used.ru_nivcsw,
    )


def program(command, times):
    all_of = [middle(values) for values in zip(*(one_program(command) for _ in range(times)))]
    took, user, system, faults, read, waits, taken = all_of
    say(
        "program",
        " ".join(command),
        f"took {took}",
        f"its own code {user}",
        f"the kernel's {system}",
        f"{faults} faults",
        f"{read} of them read",
        f"off its processor {waits + taken} times",
    )


# The kernel's part


def attribute(kind, value):
    length = 4 + len(value)
    return struct.pack("=HH", length, kind) + value + bytes(-length % 4)


def ask_links(link, kind, flags, body):
    """One request to the kernel for a network device, and its answer."""
    head = struct.pack("=IHHII", 16 + len(body), kind, 0x1 | 0x4 | flags, 1, 0)
    link.send(head + body)
    answer = link.recv(65536)
    error = struct.unpack_from("=i", answer, 16)[0]
    if error:
        raise OSError(-error, f"a network device: {os.strerror(-error)}")


def veth_made(link):
    device = struct.pack("=BxHiII", 0, 0, 0, 0, 0)
    name = lambda text: attribute(3, text.encode() + b"\0")
    peer = attribute(1, device + name("dsl-b"))
    kind = attribute(18, attribute(1, b"veth\0") + attribute(2, peer))
    ask_links(link, 16, 0x400 | 0x200, device + name("dsl-a") + kind)


def veth_gone(link):
    device = struct.pack("=BxHiII", 0, 0, 0, 0, 0)
    ask_links(link, 17, 0, device + attribute(3, b"dsl-a\0"))


def text_to(path, text):
    with open(path, "w") as file:
        file.write(text)


def in_child(does):
    """What `does` says, from a copy of this process: it leaves namespaces that are this one's."""
    read, write = os.pipe()
    number = os.fork()
    if not number:
        code = 1
        try:
            os.write(write, "\n".join(does()).encode())
            code = 0
        except OSError as why:
            os.write(write, f"steps: kernel: not all of it: {why}".encode())
        finally:
            os._exit(code)
    os.close(write)
    with os.fdopen(read) as file:
        said = file.read()
    os.waitpid(number, 0)
    if said:
        print(said, flush=True)


def pairs(names, makes, takes, times):
    """How long each of two steps takes that undo each other."""
    made, gone = [], []
    for _ in range(times):
        made.append(microseconds(makes))
        gone.append(microseconds(takes))
    return [
        f"steps: kernel: {name}: {middle(values)}, at most {round(max(values))}"
        for name, values in zip(names, (made, gone))
    ]


def spaces(times):
    lines = []
    for name, flag in NEW.items():
        values = [microseconds(lambda: checked(LIBC.unshare(flag), f"unshare {name}")) for _ in range(times)]
        lines.append(f"steps: kernel: a namespace of {name}: {middle(values)}, at most {round(max(values))}")
    return lines


def network(times):
    checked(LIBC.unshare(NEW["network"]), "unshare")
    with socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, 0) as link:
        names = ("a veth pair made", "a veth pair deleted")
        return pairs(names, lambda: veth_made(link), lambda: veth_gone(link), times)


def mounts(times):
    """In the folder that Docker has its layers in, and in mounts of its own."""
    checked(LIBC.unshare(NEW["mounts"]), "unshare")
    mount(None, "/", None, 0x4000 | 0x40000)  # MS_REC | MS_PRIVATE
    root = "/var/lib/docker/dsl-steps"
    folders = {name: f"{root}/{name}" for name in ("lower", "upper", "work", "at")}
    for folder in folders.values():
        os.makedirs(folder, exist_ok=True)
    at, lines = folders["at"], []
    layers = f"lowerdir={folders['lower']}:/etc,upperdir={folders['upper']},workdir={folders['work']}"
    kinds = [
        ("an overlay", ("overlay", at, "overlay", 0, layers)),
        ("a bind mount", ("/etc", at, None, 0x1000)),
        ("a tmpfs", ("tmpfs", at, "tmpfs")),
        ("a proc", ("proc", at, "proc")),
        ("a sysfs", ("sysfs", at, "sysfs")),
        ("a cgroup2", ("cgroup2", at, "cgroup2")),
    ]
    for name, how in kinds:
        names = (f"{name} mounted", f"{name} unmounted")
        try:
            lines += pairs(names, lambda: mount(*how), lambda: unmount(at), times)
        except OSError as why:
            lines.append(f"steps: kernel: {name}: {why}")

    def kept():
        with open(f"{root}/file", "wb") as file:
            file.write(bytes(4096))
            file.flush()
            os.fsync(file.fileno())

    lines += pairs(("a file written and synced", "and deleted"), kept, lambda: os.unlink(f"{root}/file"), times)
    subprocess.run(["rm", "-rf", root], check=True)
    return lines


def groups(times):
    group = "/sys/fs/cgroup/dsl-steps"
    lines = pairs(("a cgroup made", "a cgroup deleted"), lambda: os.mkdir(group), lambda: os.rmdir(group), times)
    os.mkdir(group)
    number = os.getpid()
    goes, comes = f"{group}/cgroup.procs", "/sys/fs/cgroup/cgroup.procs"
    names = ("a process put into a cgroup", "and out of it")
    try:
        lines += pairs(names, lambda: text_to(goes, str(number)), lambda: text_to(comes, str(number)), times)
    finally:
        os.rmdir(group)
    return lines


def copies(times):
    """runc runs from a copy of itself in memory, or through an overlay."""
    path = subprocess.run(["which", "runc"], capture_output=True, text=True, check=True).stdout.strip()
    length = os.path.getsize(path)
    held = []

    def copied():
        held.append(os.memfd_create("runc"))
        with open(path, "rb") as file:
            left = length
            while left:
                left -= os.sendfile(held[-1], file.fileno(), None, left) or left

    names = (f"{length // 1024} KiB of runc copied into memory", "and let go")
    return pairs(names, copied, lambda: os.close(held.pop()), max(times // 3, 3))


# A container


def counted():
    """What the kernel has counted since its start, of all that ran."""
    values = {}
    with open("/proc/vmstat") as file:
        values |= {name: int(value) for name, value in map(str.split, file) if name in ("pgfault", "pgmajfault")}
    with open("/proc/stat") as file:
        for line in file:
            words = line.split()
            if words[0] in ("ctxt", "processes"):
                values[words[0]] = int(words[1])
    with open("/sys/fs/cgroup/cpu.stat") as file:
        values |= {name: int(value) for name, value in map(str.split, file) if name in ("user_usec", "system_usec")}
    return values


def daemons():
    found = {}
    for name in filter(str.isdigit, os.listdir("/proc")):
        try:
            with open(f"/proc/{name}/stat") as file:
                text = file.read()
        except OSError:
            continue
        program, rest = text[text.index("(") + 1 : text.rindex(")")], text[text.rindex(")") + 2 :].split()
        if program in ("dockerd", "containerd"):
            tick = os.sysconf("SC_CLK_TCK")
            found[program] = (int(name), int(rest[7]), int(rest[11]) * 1000 // tick, int(rest[12]) * 1000 // tick)
    return found


def container(times):
    subprocess.run(RUN, check=True)
    took, before, had = [], counted(), daemons()
    for _ in range(times):
        took.append(microseconds(lambda: subprocess.run(RUN, check=True)))
    after, has = counted(), daemons()
    each = {name: round((after[name] - value) / times) for name, value in before.items()}
    say("run", "docker run", f"took {middle(took)}, at least {round(min(took))}, at most {round(max(took))}")
    say(
        "run",
        "all programs together",
        f"their own code {each.get('user_usec', 0)}",
        f"the kernel's {each.get('system_usec', 0)}",
        f"{each['pgfault']} faults",
        f"{each['pgmajfault']} of them read",
        f"{each['processes']} processes and threads",
        f"{each['ctxt']} switches",
    )
    for name, (_, faults, own, kernel) in sorted(has.items()):
        if name in had:
            _, faults_had, own_had, kernel_had = had[name]
            say(
                "run",
                name,
                f"its own code {(own - own_had) / times:.1f} ms",
                f"the kernel's {(kernel - kernel_had) / times:.1f} ms",
                f"{(faults - faults_had) // times} faults",
            )


LINE = re.compile(r"\s(?P<at>\d+\.\d+): (?P<event>\w+): (?P<rest>.*)")


def timeline(trace):
    """The programs of a trace: name, and in milliseconds from the first one when it began, had loaded and ended."""
    threads, programs, first = {}, {}, None
    last = {}
    for line in trace.splitlines():
        found = LINE.search(line)
        if not found:
            continue
        at, event, rest = float(found["at"]) * 1000, found["event"], found["rest"]
        who = re.search(r"-(\d+)\s+(?:\(.*?\)\s+)?\[", line)
        who = int(who[1]) if who else 0
        value = dict(re.findall(r"(\w+)=(\S+)", rest))
        if event == "sched_process_exec":
            first = at if first is None else first
            own = int(value["pid"])
            threads[own] = own
            programs[own] = [value["filename"], at - first, None, None]
        elif event == "task_newtask":
            owner = programs.get(threads.get(who))
            if owner and owner[2] is None:
                owner[2] = at - first
            if int(value["clone_flags"], 16) & 0x10000 and who in threads:
                threads[int(value["pid"])] = threads[who]
        elif event == "sched_process_exit" and who in threads:
            last[threads[who]] = at - first
    for own, at in last.items():
        programs[own][3] = at
    return list(programs.values())


def told(programs):
    """Lines that say it, and how long no program but the client was there."""
    lines, inner = [], []
    for name, began, loaded, ended in programs:
        ended = began if ended is None else ended
        lines.append((name, f"from {began:.1f} to {ended:.1f} ms", f"{(loaded or ended) - began:.1f} of it to load"))
        if not name.endswith("/docker"):
            inner.append((began, ended))
    client = [one for one in programs if one[0].endswith("/docker")]
    if client and client[0][3] is not None:
        end, alone, until = client[0][3], 0.0, client[0][2] or 0.0
        for began, ended in sorted(inner):
            alone += max(began - until, 0)
            until = max(until, ended)
        alone += max(end - until, 0)
        load = sum((loaded or ended or began) - began for _, began, loaded, ended in programs)
        lines.append(("in all", f"{end:.1f} ms", f"{load:.1f} loading {len(programs)} programs", f"{alone:.1f} with none but the client"))
    return lines


def traced():
    if not os.path.exists(f"{TRACE}/trace"):
        mount("tracefs", TRACE, "tracefs")
    text_to(f"{TRACE}/buffer_size_kb", "256")
    text_to(f"{TRACE}/trace", "")
    for event in EVENTS:
        text_to(f"{TRACE}/events/{event}/enable", "1")
    text_to(f"{TRACE}/tracing_on", "1")
    try:
        subprocess.run(RUN, check=True)
    finally:
        for event in EVENTS:
            text_to(f"{TRACE}/events/{event}/enable", "0")
    with open(f"{TRACE}/trace") as file:
        for name, *values in told(timeline(file.read())):
            say("run", name, *values)


def calls():
    """How many calls there are of each kind, for the client and for what the daemons do and start."""
    if subprocess.run(["which", "strace"], stdout=subprocess.DEVNULL).returncode:
        say("calls", "not counted", "there is no strace")
        return
    numbers = [str(number) for number, *_ in daemons().values()]
    beside = [word for number in numbers for word in ("-p", number)]
    file = "/tmp/dsl-steps-calls"
    watch = subprocess.Popen(["strace", "-f", "-c", "-S", "calls", "-U", "calls,name", "-o", file, *beside], stderr=subprocess.PIPE, text=True)
    # It says each program that it watches from then on.
    for _ in numbers:
        watch.stderr.readline()
    subprocess.run(["strace", "-f", "-c", "-S", "calls", "-U", "calls,name", "-o", f"{file}-client", *RUN], check=True)
    watch.terminate()
    watch.communicate()
    for name, path in (("the client", f"{file}-client"), ("the daemons and what they start", file)):
        with open(path) as said:
            rows = [line.split() for line in said if re.match(r"\s*\d+ \S", line)]
        most = [f"{words[1]} {words[0]}" for words in rows if words[1] != "total"][:16]
        say("calls", name, f"{sum(int(words[0]) for words in rows if words[1] != 'total')} in all", *most)
        os.unlink(path)


def main():
    times = int(sys.argv[1]) if len(sys.argv) > 1 else 10
    say("computer", os.uname().release, f"{os.cpu_count()} processors")
    for command in (
        ["/bin/true"],
        ["runc", "--version"],
        ["containerd-shim-runc-v2", "-v"],
        ["docker", "--version"],
        ["docker", "version"],
        ["iptables", "--version"],
        ["iptables", "-t", "nat", "-S"],
    ):
        try:
            program(command, times)
        except OSError as why:
            say("program", " ".join(command), str(why))
    for part in (spaces, network, mounts, groups, copies):
        in_child(lambda: part(times * 3))
    container(max(times // 2, 3))
    for part in (traced, calls):
        try:
            part()
        except (OSError, subprocess.SubprocessError) as why:
            say("run", part.__name__, str(why))


if __name__ == "__main__":
    main()
