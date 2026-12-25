"""Lets each Vulkan call of the scene fail once, and asks for an error instead of a crash.

    failures.py <scene> <library>

Every case is a process of its own. It is right when the scene reports an error, or when it needs
nothing of the call that failed and every pixel is right. A crash, a wrong pixel or a process that
does not end is a failure of the test.
"""

import concurrent.futures
import os
import subprocess
import sys

# How many calls of one function are tried: the first ones, and the last.
FIRST = 12
SECONDS = 120


def run(scene: str, library: str, *arguments: str) -> tuple[int | None, str]:
    try:
        done = subprocess.run(
            [scene, library, *arguments], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=SECONDS
        )
    except subprocess.TimeoutExpired as expired:
        return None, (expired.stdout or b"").decode(errors="replace")
    return done.returncode, done.stdout.decode(errors="replace")


def main() -> int:
    scene, library = sys.argv[1:]
    code, output = run(scene, library, "calls")
    if code != 0:
        print(output)
        print(f"the scene does not work without a failure: {code}")
        return 1
    counts = {}
    for line in output.splitlines():
        if line.startswith("calls "):
            _, name, count = line.split()
            counts[name] = int(count)

    cases = []
    for name, count in counts.items():
        cases += [(name, call) for call in range(1, min(count, FIRST) + 1)]
        if count > FIRST:
            cases.append((name, count))

    totals = {"reported": 0, "harmless": 0, "not reached": 0, "wrong": 0}
    harmless = {}
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        runs = pool.map(lambda case: run(scene, library, "fail", case[0], str(case[1])), cases)
        for (name, call), (code, output) in zip(cases, runs):
            if code == 10:
                totals["reported"] += 1
            elif code == 0 and "scene: call" not in output:
                # how often the thread that waits for events calls Vulkan is different in each run
                totals["not reached"] += 1
            elif code == 0:
                totals["harmless"] += 1
                harmless.setdefault(name, []).append(call)
            else:
                totals["wrong"] += 1
                how = "does not end" if code is None else f"ends with {code}"
                print(f"--- call {call} of {name} fails: the scene {how}\n{output}")

    for name, calls in sorted(harmless.items()):
        print(f"every pixel is right without {name}, call {', '.join(map(str, calls))}")
    print(f"{len(cases)} calls of {len(counts)} functions: " + ", ".join(f"{n} {what}" for what, n in totals.items()))
    return 1 if totals["wrong"] or not totals["reported"] else 0


if __name__ == "__main__":
    sys.exit(main())
