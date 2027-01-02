# SPDX-License-Identifier: Apache-2.0
"""Checks the files that were built, on any computer: nothing is started.

What is looked at is what macOS's kernel and dyld read of a file: its type, its name, the libraries
it needs and where each of its undefined names comes from, what runs before main(), and the
signature.
"""

import pathlib
import re
import subprocess

import macho
from libraries import NOT_MADE, SYSTEM

LIBSYSTEM = "/usr/lib/libSystem.B.dylib"
ABOVE = ["/usr/lib/libc++.1.dylib", "/usr/lib/libc++abi.dylib", "/usr/lib/libobjc.A.dylib",
         "/usr/lib/libncurses.5.4.dylib"]
# Only these run something of their own when they are loaded. libSystem's members are started by
# libSystem, in its order. libobjc is started by libdispatch, and ends the program when it finds
# that a compiler gave it a static initializer.
MAY_START = {LIBSYSTEM, "/usr/lib/libc++.1.dylib", "/usr/lib/libc++abi.dylib"}
# What each start or program of this layer stands on.
NEEDED = {
    f"{SYSTEM}/libsystem_kernel.dylib": 
        "_write _mmap _mach_msg2_trap _task_self_trap ___error _open$NOCANCEL _task_info "
        "__kernelrpc_mach_vm_map",
    f"{SYSTEM}/libsystem_platform.dylib": "_memmove _strlen __simple_vdprintf _setjmp",
    f"{SYSTEM}/libsystem_pthread.dylib": "_pthread_create _pthread_mutex_lock ___pthread_init",
    f"{SYSTEM}/libsystem_malloc.dylib": "_malloc _free _malloc_zone_malloc ___malloc_init",
    f"{SYSTEM}/libsystem_c.dylib":
        "_printf _fopen _nanosleep$NOCANCEL _opendir$INODE64 _regcomp "
        "__libc_initializer _realpath$DARWIN_EXTSN",
    f"{SYSTEM}/libdyld.dylib": "_dlopen _dlsym _dladdr __dyld_initializer __tlv_bootstrap",
    f"{SYSTEM}/libdispatch.dylib": "_dispatch_async _dispatch_main _libdispatch_init",
    f"{SYSTEM}/libsystem_info.dylib": "_getaddrinfo _getpwnam",
    f"{SYSTEM}/libsystem_blocks.dylib": "__Block_copy __NSConcreteStackBlock",
    f"{SYSTEM}/libunwind.dylib": "__Unwind_RaiseException _unw_step",
    "/usr/lib/libobjc.A.dylib":
        "_objc_msgSend _objc_retain _objc_release __objc_init _OBJC_CLASS_$_NSObject",
    # dyld looks for each of these as it starts a program that has C++ of its own, and ends it without one.
    "/usr/lib/libc++abi.dylib":
        "___cxa_throw __Znwm __ZnwmRKSt9nothrow_t __Znam __ZnamRKSt9nothrow_t __ZdlPv "
        "__ZdlPvRKSt9nothrow_t __ZdlPvm __ZdaPv __ZdaPvRKSt9nothrow_t __ZdaPvm __ZnwmSt11align_val_t "
        "__ZnwmSt11align_val_tRKSt9nothrow_t __ZnamSt11align_val_t __ZnamSt11align_val_tRKSt9nothrow_t "
        "__ZdlPvSt11align_val_t __ZdlPvSt11align_val_tRKSt9nothrow_t __ZdlPvmSt11align_val_t "
        "__ZdaPvSt11align_val_t __ZdaPvSt11align_val_tRKSt9nothrow_t __ZdaPvmSt11align_val_t "
        "__ZnwmSt19__type_descriptor_t __ZnamSt19__type_descriptor_t",
}


class Check:
    def __init__(self, builder, members):
        self.b = builder
        self.root = builder.root
        self.members = members
        self.wrong = []
        self.exported = {}
        self.files = {}

    def say(self, file, what):
        self.wrong.append(f"{file}: {what}")

    def names(self, path, *options):
        done = subprocess.run([self.b.tool("llvm-nm"), *options, str(path)], text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if done.returncode:
            self.say(path.name, done.stdout.strip()[:300])
            return []
        return [line.split()[-1] for line in done.stdout.splitlines()
                if line.strip() and not line.endswith(": no symbols") and line != "no symbols"]

    def exports(self, install):
        """Every name a program gets from a library, with those it passes on of others."""
        if install not in self.exported:
            self.exported[install] = set()
            file = self.files.get(install)
            if file is not None:
                found = set(self.names(self.root / install[1:], "-gUj"))
                for other in file.named(macho.LC_REEXPORT_DYLIB):
                    found |= self.exports(other)
                self.exported[install] = found
        return self.exported[install]

    def anybody(self, wanted, name):
        """Whether a library exports `wanted`, or the file called `name` itself."""
        if any(wanted in self.exports(install) for install in self.files):
            return True
        return name not in self.files and wanted in self.names(self.root / name, "-gUj")

    def common(self, name, file, data):
        if not macho.signed(data):
            self.say(name, "its signature is not of its pages")
        if file.named(macho.LC_RPATH):
            self.say(name, "has a search path of the computer that built it")
        if file.one(macho.LC_UUID) is None:
            self.say(name, "has no number of its own (LC_UUID), without which dyld takes no library")
        build = file.one(macho.LC_BUILD_VERSION)
        if build is None or int.from_bytes(build[8:12], "little") != 1:
            self.say(name, "is not for macOS")
        needed = file.named(*macho.DEPENDENCIES)
        for library in sorted(set(needed)):
            if library not in self.files:
                self.say(name, f"needs {library}, which was not built")
            if needed.count(library) > 1:
                self.say(name, f"names {library} {needed.count(library)} times, which dyld refuses")
        for wanted, number in file.imports():
            # 0 is the file itself, and the last few say that any library or the program may have it.
            if number == 0xFD and not self.anybody(wanted, name):
                self.say(name, f"looks for {wanted} everywhere, and nobody has it")
            if number == 0 or number > 0xF0:
                continue
            library = needed[number - 1] if number <= len(needed) else f"library {number} of {len(needed)}"
            if wanted not in self.exports(library):
                self.say(name, f"looks for {wanted} in {library}, which does not have it")
        starts = [section.name for section in file.initializers()]
        if starts and name not in MAY_START and file.type != macho.MH_EXECUTE:
            self.say(name, f"runs something of its own when it is loaded ({', '.join(starts)})")

    def undefined(self, name, file, path):
        """Each name a file needs is in a library it names."""
        have = set()
        for library in file.named(*macho.DEPENDENCIES):
            have |= self.exports(library)
        return sorted(set(self.names(path, "-uj")) - have)

    def library(self, install, file):
        if file.type != macho.MH_DYLIB:
            self.say(install, f"is of type {file.type}, not a library")
        if file.named(macho.LC_ID_DYLIB) != [install]:
            self.say(install, f"is called {file.named(macho.LC_ID_DYLIB)}")
        missing = set(NEEDED.get(install, "").split()) - self.exports(install)
        if missing:
            self.say(install, f"does not have {' '.join(sorted(missing))}")

    def libsystem(self):
        file = self.files.get(LIBSYSTEM)
        if file is None:
            return
        passed_on = set(file.named(macho.LC_REEXPORT_DYLIB))
        wanted = {f"{SYSTEM}/lib{name}.dylib" for name in self.members}
        if passed_on != wanted:
            self.say(LIBSYSTEM, f"passes on another list than its members: {passed_on ^ wanted}")
        if not file.initializers():
            self.say(LIBSYSTEM, "does not start its members")
        for name in ("requiredlibs", "optionallibs"):
            for line in (self.b.src / "Libsystem" / name).read_text().splitlines():
                if line.split() and not set(line.split()) & (set(self.members) | set(NOT_MADE)):
                    self.say(LIBSYSTEM, f"{line} of Apple's list is neither made nor explained")

    def dispatch(self):
        """libdispatch looks for a class's own functions right behind the class. Nothing says so to a linker but the
        order that Apple lists, and with another one the first object that is let go of ends the program."""
        install = f"{SYSTEM}/libdispatch.dylib"
        if install not in self.files:
            return
        done = subprocess.run([self.b.tool("llvm-nm"), "--defined-only", str(self.root / install[1:])],
                              text=True, check=True, stdout=subprocess.PIPE)
        at = {line.split()[-1]: int(line.split()[0], 16) for line in done.stdout.splitlines() if line.strip()}
        pairs = [(name, name.removeprefix("__OS_").removesuffix("_vtable")) for name in at
                 if re.fullmatch(r"__OS_dispatch_\w+_vtable", name)]
        # A class of Objective-C is five pointers.
        apart = [called for name, called in pairs if at[name] != at.get(f"_OBJC_CLASS_$_OS_{called}", 0) + 40]
        if apart:
            self.say("libdispatch", f"has the functions of {' '.join(sorted(apart))} elsewhere than behind the class")
        if len(pairs) < 15:
            self.say("libdispatch", f"only {len(pairs)} classes with functions of their own were found")

    def math(self):
        """Every function the headers of <math.h> declare for a program is in libSystem."""
        declared = set()
        for header in ("math.h", "fenv.h", "complex.h"):
            text = (self.b.sdk / "usr/include" / header).read_text(errors="replace")
            text = re.sub(r"/\*.*?\*/|//[^\n]*", "", text, flags=re.S)
            declared |= {f"_{name}" for name in re.findall(
                r"^\s*extern\s[^;{}()]*?\b(\w+)\s*\(", text, flags=re.M)}
        missing = declared - self.exports(f"{SYSTEM}/libsystem_m.dylib") - self.exports(LIBSYSTEM)
        if missing:
            self.say("libsystem_m", f"does not have {' '.join(sorted(missing))}")
        if len(declared) < 200:
            self.say("libsystem_m", f"only {len(declared)} functions were found in the headers")

    def dyld(self):
        path = self.root / "usr/lib/dyld"
        if not path.exists():
            self.say("dyld", "was not built")
            return
        data = path.read_bytes()
        file = macho.File(data)
        self.common("dyld", file, data)
        if file.type != macho.MH_DYLINKER:
            self.say("dyld", f"is of type {file.type}, not the dynamic linker")
        if file.named(macho.LC_ID_DYLINKER) != ["/usr/lib/dyld"]:
            self.say("dyld", "does not say that it is /usr/lib/dyld")
        if file.named(*macho.DEPENDENCIES):
            self.say("dyld", "needs a library")
        code = next(section for section in file.sections if section.name == "__text")
        if not code.address <= (file.entry() or 0) < code.address + code.size:
            self.say("dyld", "starts outside of its code")
        if file.one(macho.LC_DYLD_CHAINED_FIXUPS) is None:
            self.say("dyld", "has no chained fixups, with which it moves itself")
        undefined = self.names(path, "-uj")
        if undefined:
            self.say("dyld", f"has undefined names: {' '.join(undefined)}")

    def program(self, name):
        path = self.root / name
        if not path.exists():
            self.say(name, "was not built")
            return
        data = path.read_bytes()
        file = macho.File(data)
        self.common(name, file, data)
        if file.type != macho.MH_EXECUTE or file.one(macho.LC_MAIN) is None:
            self.say(name, "is not a program with a main()")
        if file.named(macho.LC_LOAD_DYLINKER) != ["/usr/lib/dyld"]:
            self.say(name, "does not ask for /usr/lib/dyld")
        if LIBSYSTEM not in file.named(*macho.DEPENDENCIES):
            self.say(name, "does not need libSystem")
        left = self.undefined(name, file, path)
        if left:
            self.say(name, f"needs names nobody has: {' '.join(left)}")

    def make(self, programs):
        """Checks everything, and writes what each file has and needs to out/lists."""
        lists = self.b.out / "lists"
        lists.mkdir(parents=True, exist_ok=True)
        wanted = [f"{SYSTEM}/lib{name}.dylib" for name in self.members] + [LIBSYSTEM, *ABOVE]
        contents = {}
        for install in wanted:
            path = self.root / install[1:]
            if path.exists():
                contents[install] = path.read_bytes()
                self.files[install] = macho.File(contents[install])
            else:
                self.say(install, "was not built")
        for install, file in self.files.items():
            self.common(install, file, contents[install])
            self.library(install, file)
            left = self.undefined(install, file, self.root / install[1:])
            if left:
                self.say(install, f"needs names nobody has: {' '.join(left)}")
            lines = ["needs:", *(f"  {name}" for name in file.named(*macho.DEPENDENCIES)),
                     "has:", *(f"  {name}" for name in sorted(self.exports(install)))]
            if install != LIBSYSTEM:
                (lists / f"{pathlib.PurePath(install).stem}.txt").write_text("\n".join(lines) + "\n")
        self.libsystem()
        self.dispatch()
        self.math()
        self.dyld()
        for name in ("hello", *programs):
            self.program(name)
        return self.wrong
