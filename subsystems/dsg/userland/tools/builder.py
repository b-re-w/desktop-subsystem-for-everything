# SPDX-License-Identifier: Apache-2.0
"""Compiles and links, and goes on past what fails: one run is to name every failure."""

import concurrent.futures
import dataclasses
import os
import pathlib
import re
import shlex
import shutil
import subprocess

import macho

# What the compiler and the linker write in front of what is wrong.
WRONG = re.compile(r"(?:fatal )?error:|undefined symbol|duplicate symbol")


@dataclasses.dataclass
class Unit:
    """One source, and the flags that are its own."""

    source: pathlib.Path
    flags: list


@dataclasses.dataclass
class Failure:
    library: str
    what: str
    first: str


class Builder:
    def __init__(self, here, work, macos, llvm, jobs):
        self.here = here
        self.work = work
        self.src = work / "src"
        self.obj = work / "obj"
        self.out = work / "out"
        self.sdk = work / "sdk"
        self.root = work / "root"
        self.first = work / "first"
        self.macos = macos
        self.llvm = pathlib.Path(llvm)
        self.jobs = jobs
        self.failures = []
        self.compiled = {}
        self.ccache = shutil.which("ccache")
        self.log_folder = self.out / "logs"
        self.log_folder.mkdir(parents=True, exist_ok=True)

    # Commands

    def tool(self, name):
        return str(self.llvm / name)

    def target(self):
        return [f"--target=x86_64-apple-macos{self.macos}", "-isysroot", str(self.sdk)]

    def compiler(self, source):
        """The compiler, and what every file of this kind is compiled with."""
        suffix = source.suffix
        plus = suffix in (".cpp", ".cc", ".mm")
        command = [self.ccache] if self.ccache else []
        command += [self.tool("clang++" if plus else "clang"), *self.target()]
        # Paths of this computer do not get into what is built.
        command += [f"-ffile-prefix-map={self.src}=", f"-ffile-prefix-map={self.here}=dsg"]
        # Without the lines of the source in what the compiler says: logs are handed out.
        command += ["-w", "-fno-caret-diagnostics"]
        if plus:
            command += ["-stdlib++-isystem", str(self.sdk / "usr/include/c++/v1")]
        if suffix == ".s":
            # Apple's assembler sources all go through the preprocessor.
            command += ["-x", "assembler-with-cpp", "-fno-dollars-in-identifiers"]
        return command

    def log(self, library, text):
        with open(self.log_folder / f"{library}.log", "a", encoding="utf-8") as file:
            file.write(text)

    def fail(self, library, what, output):
        lines = [line.strip() for line in output.splitlines() if WRONG.search(line)]
        first = lines[0] if lines else (output.strip().splitlines() or ["no message"])[-1]
        self.failures.append(Failure(library, what, self.short(first)))

    def short(self, text):
        for folder in (self.src, self.sdk, self.obj, self.here):
            text = text.replace(str(folder) + "/", "")
        return text[:400]

    def run(self, library, what, command, **options):
        """Runs one command of a step. A failure is recorded and the build goes on."""
        environment = {**os.environ, **options.pop("env", {})}
        done = subprocess.run(
            [str(part) for part in command],
            env=environment,
            text=True,
            errors="replace",
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            **options,
        )
        if done.stdout or done.returncode:
            told = shlex.join(str(part) for part in command)
            self.log(library, f"### {what} ({done.returncode})\n{told}\n{done.stdout}\n")
        if done.returncode:
            self.fail(library, what, done.stdout)
        return done.returncode == 0

    # Compiling

    def compile(self, library, units, flags):
        """The objects of a library's sources. One that does not compile is left out."""
        folder = self.obj / library
        folder.mkdir(parents=True, exist_ok=True)
        jobs = []
        used = set()
        for unit in units:
            name = re.sub(r"[^A-Za-z0-9_.]", "_", self.short(str(unit.source)))
            # One source may be compiled more than once, with flags that make another variant.
            stem, number = name, 1
            while name in used:
                number += 1
                name = f"{stem}.{number}"
            used.add(name)
            target = folder / f"{name}.o"
            target.unlink(missing_ok=True)
            command = [
                *self.compiler(unit.source), *flags, *unit.flags, "-c", unit.source, "-o", target
            ]
            jobs.append((self.short(str(unit.source)), command, target))
        with concurrent.futures.ThreadPoolExecutor(self.jobs) as pool:
            done = list(pool.map(lambda job: self.run(library, job[0], job[1]), jobs))
        objects = [job[2] for job, good in zip(jobs, done) if good]
        before = self.compiled.get(library, (0, 0))
        self.compiled[library] = (before[0] + len(objects), before[1] + len(jobs))
        print(f"{library}: {len(objects)} of {len(jobs)} files compiled", flush=True)
        return objects

    def archive(self, library, objects, path):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
        listed = self.obj / library / "archive.txt"
        listed.parent.mkdir(parents=True, exist_ok=True)
        listed.write_text("\n".join(f'"{item}"' for item in objects))
        self.run(library, "archive", [self.tool("llvm-ar"), "rcsD", path, f"@{listed}"])
        return path

    # Linking

    def link(self, library, objects, output, arguments):
        output.parent.mkdir(parents=True, exist_ok=True)
        output.unlink(missing_ok=True)
        listed = self.obj / library / "objects.txt"
        listed.parent.mkdir(parents=True, exist_ok=True)
        listed.write_text("\n".join(str(item) for item in objects) + "\n")
        command = [
            self.tool("clang"), *self.target(), "-fuse-ld=lld", "-nostdlib",
            # Two aliases of one symbol and a member two libraries have are no surprise here;
            # what is wrong is an error.
            "-Wl,-w", "-Wl,-adhoc_codesign", "-Wl,-fixup_chains", "-Wl,--error-limit=0",
            *arguments, f"-Wl,-filelist,{listed}", "-o", output,
        ]
        if not self.run(library, f"link {output.name}", command):
            return False
        # lld names a library that is passed on twice.
        made = output.read_bytes()
        once = macho.without_doubles(made)
        if once is not made:
            output.write_bytes(once)
        return True

    def dylib(self, library, objects, tree, install, arguments, version="1", compatibility="1"):
        return self.link(
            library, objects, pathlib.Path(f"{tree}{install}"),
            [
                "-dynamiclib", f"-Wl,-install_name,{install}",
                f"-Wl,-current_version,{version}",
                f"-Wl,-compatibility_version,{compatibility}",
                *arguments,
            ],
        )

    # What came of it

    def summary(self):
        lines = ["compiled files of each library:"]
        for library, (good, all_of_them) in sorted(self.compiled.items()):
            lines.append(f"  {library:<24} {good:>4} of {all_of_them}")
        lines.append("")
        if not self.failures:
            lines.append("nothing failed")
        else:
            lines.append(f"{len(self.failures)} steps failed, each with the first thing it says:")
            library = None
            for failure in sorted(self.failures, key=lambda item: item.library):
                if failure.library != library:
                    library = failure.library
                    lines.append(f"{library}:")
                lines.append(f"  {failure.what}\n      {failure.first}")
        return "\n".join(lines) + "\n"
