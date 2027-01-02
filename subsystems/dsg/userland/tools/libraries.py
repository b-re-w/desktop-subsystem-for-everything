# SPDX-License-Identifier: Apache-2.0
"""How each library of the lowest layer is built: its files, the settings its own project has for
them, and how it is linked.

libSystem's members call each other in circles. Each is linked twice: first alone, so that there is
a library with its names, and then against the first ones of all others, where a name nobody has is
an error. What a run needs is only the second ones (root/).
"""

import hashlib
import os
import pathlib
import re
import shutil
import subprocess
import sys

import macho
from builder import Unit
from headers import mig
from pbxproj import Project

SYSTEM = "/usr/lib/system"
# This folder's own headers, before what the published ones have under the same name.
OWN = ["-iwithsysroot", "/usr/local/include"]
PRIVATE = [*OWN, "-iwithsysroot", "/System/Library/Frameworks/System.framework/PrivateHeaders"]
# A library that is linked before those it calls: a name nobody has is left open.
ANY_NAME = "-Wl,-undefined,dynamic_lookup"
COMPILED = (".c", ".s", ".S", ".cpp", ".mm", ".m")

# libSystem's list (requiredlibs and optionallibs) has these too. They are not made, for the reason
# said here, and nothing that is made calls them: a call would be an undefined name.
NOT_MADE = {
    "cache": "not published",
    "commonCrypto": "stands on corecrypto, whose licence does not let it be built",
    "system_coreservices": "not published",
    "system_dnssd": "mDNSResponder's client; its server is not here",
    "keymgr": "not published",
    "quarantine": "not published",
    "system_containermanager": "not published",
    "system_darwindirectory": "not published",
    "system_eligibility": "not published",
    "system_featureflags": "not published",
    "system_networkextension": "not published",
    "system_secinit": "not published",
    "system_symptoms": "not published",
    "system_trial": "not published",
}


def includes(root, folders):
    return [flag for folder in folders.split() for flag in ("-I", str(root / folder))]


def aliases(path, prefix=""):
    """-alias for each line of one of Apple's alias files: a name, and the other name it has."""
    result = []
    for line in path.read_text().splitlines():
        parts = line.split("#")[0].split()
        if len(parts) == 2 and parts[0].startswith(prefix):
            result.append(f"-Wl,-alias,{parts[0]},{parts[1]}")
    return result


def cmake_list(path, name):
    """The files of the first set(<name> ...) of a CMakeLists.txt."""
    body = re.search(rf"^\s*set\({name}\s(.*?)\)", path.read_text(), flags=re.M | re.S).group(1)
    return re.sub(r"#[^\n]*", "", body).split()


class Libraries:
    def __init__(self, builder, pins, kernel):
        self.b = builder
        self.here = builder.here
        self.src = builder.src
        self.sdk = builder.sdk
        self.pins = pins
        self.kernel = kernel
        self.members = {}
        self.made = builder.obj / "made"
        self.made.mkdir(parents=True, exist_ok=True)

    # Shared parts

    def project(self, path, target):
        """The files of one target of a project, as (path, the file's own flags)."""
        project = Project(self.src / path / "project.pbxproj")
        result = []
        for name, flags in project.sources(target):
            flags = flags.replace("$(FreeBSD_CFLAGS)", "").replace('$(SRCROOT)', str(project.folder))
            # Of Apple's own compiler alone, and about its allocator.
            flags = flags.replace("-fno-typed-memory-operations", "")
            result.append((project.folder, name, flags.split()))
        return result

    def units(self, path, target, leave_out=()):
        return [
            Unit(folder / name, flags)
            for folder, name, flags in self.project(path, target)
            if name.endswith(COMPILED) and name not in leave_out
        ]

    def own(self, name, *flags):
        return Unit(self.here / "lib" / name, list(flags))

    def member(self, name, objects, *arguments, version="1"):
        """A library of libSystem: linked alone now, and against the others by umbrella()."""
        self.members[name] = (objects, list(arguments), version)
        self.b.dylib(
            name, objects, self.b.first, f"{SYSTEM}/lib{name}.dylib",
            [ANY_NAME, *arguments], version)

    def crash_info(self):
        objects = self.b.compile("crash_info", [self.own("crash_info.c")], ["-Os"])
        self.crash = str(self.b.archive("crash_info", objects, self.b.obj / "libcrash_info.a"))

    # The compiler's own libraries, from LLVM

    def compiler_rt(self):
        root = self.src / "llvm/compiler-rt/lib/builtins"
        lists = root / "CMakeLists.txt"
        names = []
        for group in ("GENERIC_SOURCES", "GENERIC_TF_SOURCES", "BF16_SOURCES",
                      "x86_80_BIT_SOURCES"):
            names += [name for name in cmake_list(lists, group) if "$" not in name]
        names += """emutls.c enable_execute_stack.c eprintf.c atomic_flag_clear.c
            atomic_flag_clear_explicit.c atomic_flag_test_and_set.c
            atomic_flag_test_and_set_explicit.c atomic_signal_fence.c atomic_thread_fence.c
            gcc_personality_v0.c clear_cache.c atomic.c""".split()
        machine = """cpu_model/x86.c i386/fp_mode.c x86_64/floatdidf.c x86_64/floatdisf.c
            x86_64/floatdixf.c x86_64/floatundidf.S x86_64/floatundisf.S
            x86_64/floatundixf.S""".split()
        replaced = {pathlib.PurePath(name).stem for name in machine}
        # Not in macOS's (Darwin-excludes/osx.txt).
        replaced |= set("apple_versioning addtf3 divtf3 multf3 powitf2 subtf3 trampoline_setup".split())
        names = [name for name in dict.fromkeys(names)
                 if pathlib.PurePath(name).stem not in replaced]
        objects = self.b.compile(
            "compiler_rt", [Unit(root / name, []) for name in names + machine],
            ["-fPIC", "-O3", "-fomit-frame-pointer", "-I", str(root)])
        self.b.archive("compiler_rt", objects, self.b.obj / "libcompiler_rt.a")
        # What asks the processor for its kind does so before main(), for names the library keeps
        # to itself. A program that asks has its own copy, from the compiler's archive.
        objects = [item for item in objects if "cpu_model" not in item.name]
        self.member("compiler_rt", objects, version=self.pins["llvm_version"])

    def unwind(self):
        root = self.src / "llvm/libunwind"
        units = []
        for name in """libunwind.cpp Unwind-EHABI.cpp Unwind-seh.cpp UnwindLevel1.c
                UnwindLevel1-gcc-ext.c Unwind-sjlj.c Unwind-wasm.c UnwindRegistersRestore.S
                UnwindRegistersSave.S""".split():
            flags = {
                ".cpp": ["-std=c++17", "-fstrict-aliasing", "-fno-exceptions", "-fno-rtti"],
                ".c": ["-std=c99", "-fexceptions"],
            }.get(pathlib.PurePath(name).suffix, [])
            units.append(Unit(root / "src" / name, flags))
        objects = self.b.compile("unwind", units, [
            "-O3", "-DNDEBUG", "-D_LIBUNWIND_IS_NATIVE_ONLY", "-funwind-tables",
            *includes(root, "include src")])
        self.member("unwind", objects, version=self.pins["llvm_version"])

    CXX = ["-std=c++23", "-O3", "-DNDEBUG", "-fPIC", "-fsized-deallocation",
           "-D_LIBCPP_BUILDING_LIBRARY", "-DLIBC_NAMESPACE=__llvm_libc_common_utils"]

    def cxxabi(self):
        root = self.src / "llvm"
        names = """cxa_aux_runtime cxa_default_handlers cxa_demangle cxa_exception_storage cxa_guard
            cxa_handlers cxa_vector cxa_virtual stdlib_exception stdlib_stdexcept stdlib_typeinfo
            abort_message fallback_malloc private_typeinfo stdlib_new_delete cxa_exception
            cxa_personality""".split()
        self.cxxabi_objects = self.b.compile(
            "c++abi", [Unit(root / f"libcxxabi/src/{name}.cpp", []) for name in names]
            + [Unit(self.b.here / "lib/typed_new.cpp", [])],
            [*self.CXX, "-funwind-tables", "-D_LIBCXXABI_BUILDING_LIBRARY",
             *includes(root, "libcxxabi/include libcxx/src libc")])
        self.b.dylib("c++abi", self.cxxabi_objects, self.b.first, "/usr/lib/libc++abi.dylib",
                     [ANY_NAME, self.crash])

    def cxx_units(self):
        root = self.src / "llvm/libcxx/src"
        names = [name for name in cmake_list(root / "CMakeLists.txt", "LIBCXX_SOURCES")
                 if name.endswith(".cpp") and name != "new.cpp"]
        names += """atomic.cpp barrier.cpp condition_variable.cpp condition_variable_destructor.cpp
            future.cpp mutex.cpp mutex_destructor.cpp shared_mutex.cpp thread.cpp random.cpp
            fstream.cpp ios.cpp ios.instantiations.cpp iostream.cpp locale.cpp ostream.cpp regex.cpp
            strstream.cpp filesystem/directory_entry.cpp filesystem/directory_iterator.cpp
            filesystem/operations.cpp""".split()
        return [Unit(root / name, []) for name in dict.fromkeys(names)]

    def cxx_flags(self):
        root = self.src / "llvm"
        return [*self.CXX, "-faligned-allocation", "-fvisibility=hidden",
                "-fvisibility-inlines-hidden", "-D_LIBCPP_REMOVE_TRANSITIVE_INCLUDES",
                "-DLIBCXX_BUILDING_LIBCXXABI", *includes(root, "libcxx/src libc libcxxabi/include")]

    def cxx(self):
        self.cxx_objects = self.b.compile("c++", self.cxx_units(), self.cxx_flags())
        self.b.dylib("c++", self.cxx_objects, self.b.first, "/usr/lib/libc++.1.dylib",
                     [ANY_NAME, self.crash])

    # The kernel's side of libSystem

    def system_kernel(self):
        root = self.src / "xnu/libsyscall"
        library = "system_kernel"
        calls = self.made / "syscalls"
        shutil.rmtree(calls, ignore_errors=True)
        calls.mkdir()
        self.b.run(library, "the system calls' stubs", [
            "perl", root / "xcodescripts/create-syscalls.pl", self.src / "xnu/bsd/kern/syscalls.master",
            root / "custom", root / "Platforms", "MacOSX", calls], env={"ARCHS": "x86_64"})
        stubs = calls / "stubs.list"
        listed = stubs.read_text().split() if stubs.exists() else []

        # Two of the kernel's folders, without the others beside them.
        narrow = self.made / "osfmk"
        narrow.mkdir(exist_ok=True)
        for name in ("x86_64", "kern"):
            if not (narrow / name).is_symlink():
                (narrow / name).symlink_to(self.src / "xnu/osfmk" / name)

        static = self.project("xnu/libsyscall/Libsyscall.xcodeproj", "Libsyscall_static")
        messages = self.made / "mig"
        messages.mkdir(exist_ok=True)
        users = []
        for folder, name, _ in static:
            if name.endswith(".defs"):
                stem = pathlib.PurePath(name).stem
                user = messages / f"{stem}User.c"
                if self.generate(library, name, lambda: mig(
                        self.kernel, self.sdk,
                        ["-DKOBJECT_SERVER", f"-I{self.src / 'xnu/osfmk'}", "-user", user,
                         "-header", messages / f"{stem}.h", "-server", "/dev/null", folder / name],
                        self.b.llvm)):
                    users.append(Unit(user, []))

        flags = """-Os -fdollars-in-identifiers -fno-common -fno-stack-protector
            -fno-stack-check -fno-builtin-calloc -momit-leaf-frame-pointer -DLIBSYSCALL_INTERFACE
            -D__DARWIN_VERS_1050=1 -DNO_SYSCALL_LEGACY -DCF_OPEN_SOURCE -DCF_EXCLUDE_CSTD_HEADERS
            -D_FORTIFY_SOURCE=0 -Wno-int-conversion -DSYSCALL_PRE1050""".split()
        flags += includes(root, "mach os wrappers wrappers/string wrappers/libproc "
                          "wrappers/libproc/spawn wrappers/spawn custom")
        flags += ["-I", str(messages), "-I", str(calls), "-I", str(narrow),
                  "-I", str(self.sdk / "internal"), *PRIVATE]
        sources = [Unit(folder / name, own) for folder, name, own in static
                   if name.endswith(COMPILED)]
        sources += self.units("xnu/libsyscall/Libsyscall.xcodeproj", "Libsyscall_dynamic")
        sources += users
        # custom.s writes a macro right after the $ of a number.
        sources += [Unit(pathlib.Path(name), ["-fno-dollars-in-identifiers"]
                         if name.endswith("/custom.s") else []) for name in listed]
        for unit in sources:
            if unit.source.suffix == ".c":
                unit.flags.append("-std=gnu11")
        objects = self.b.compile(library, sources, flags)
        # dyld has its own copy, without the calls into Libc.
        self.b.archive("dyld_syscall",
                       [item for item in objects if "wrappers__libc_funcptr.c" not in item.name],
                       self.b.obj / "dyld/libsyscall.a")
        self.member(library, objects, self.crash, version=self.pins["xnu_version"])

    def generate(self, library, what, make):
        """A step that makes a source. It fails as a compiler does."""
        try:
            make()
            return True
        except Exception as error:  # noqa: BLE001: the run goes on and names it
            self.b.log(library, f"### {what}\n{error}\n")
            self.b.fail(library, what, str(error))
            return False

    PLATFORM = """-Os -fno-stack-protector -fdollars-in-identifiers -fno-common
        -momit-leaf-frame-pointer -D_FORTIFY_SOURCE=0 -DCONFIG_MTE=0 -DOSATOMIC_USE_INLINED=0
        -DOSATOMIC_DEPRECATED=0 -Wno-int-conversion""".split()

    def system_platform(self):
        root = self.src / "libplatform"
        inside = [*includes(root, "private include internal src/os/resolver"), *PRIVATE]

        def files(folders):
            return [path for folder in folders.split()
                    for path in sorted((root / "src" / folder).glob("*"))
                    if path.suffix in COMPILED]

        # bzero.c has a memset() of its own, and the library exports another under that name.
        units = [Unit(path, ["-Dmemset=_platform_bzero_memset"] if path.name == "bzero.c" else [])
                 for path in files(". atomics atomics/common atomics/x86_64 cachecontrol/generic "
                                   "cachecontrol/x86_64 setjmp/generic setjmp/x86_64 simple "
                                   "string/generic string/x86_64 timingsafe/x86_64 "
                                   "ucontext/generic ucontext/x86_64")]
        for unit in units:
            unit.flags += ["-DOSSPINLOCK_USE_INLINED=1", "-DOS_UNFAIR_LOCK_INLINE=0"]
        units += [Unit(path, ["-DOSSPINLOCK_USE_INLINED=0", "-DOSSPINLOCK_DEPRECATED=0",
                              "-DOS_UNFAIR_LOCK_INLINE=0"]) for path in files("os")]
        objects = self.b.compile("system_platform", units, [*self.PLATFORM, *inside])
        self.member(
            "system_platform", objects, self.crash,
            *aliases(root / "xcodeconfig/libplatform.aliases"),
            *aliases(self.src / "Libc/xcodescripts/alias.list"), "-Wl,-alias,_flsll,_flsl",
            version=self.pins["libplatform_version"])

        # dyld's copy: it is compiled for a program that has no libSystem.
        units = [Unit(path, []) for path in files("string/generic simple atomics atomics/common os")]
        units += [Unit(root / "src/atomics/x86_64" / name, []) for name in ("OSAtomic.s", "pfz.s")]
        objects = self.b.compile("dyld_platform", units, [
            *self.PLATFORM, "-ffreestanding", "-fno-builtin", "-DVARIANT_DYLD=1",
            "-DVARIANT_STATIC=1", "-DVARIANT_NO_RESOLVERS=1", "-DLONG_BIT=__LONG_WIDTH__",
            "-DOSSPINLOCK_USE_INLINED=0", "-DOSSPINLOCK_DEPRECATED=0", "-DOS_UNFAIR_LOCK_INLINE=0",
            *inside])
        self.b.archive("dyld_platform", objects, self.b.obj / "dyld/libplatform.a")

    def system_pthread(self):
        root = self.src / "libpthread"
        # Set by a build of Apple's in a chroot, and declared by a header that is not published.
        chrooted = self.made / "os_xbs_chrooted.h"
        chrooted.write_text("#ifndef __ASSEMBLER__\n#include <stdbool.h>\n"
                            "extern bool _os_xbs_chrooted;\n#endif\n")
        flags = """-Os -fno-common -fno-stack-protector -fno-stack-check -fno-builtin
            -momit-leaf-frame-pointer -D__LIBC__ -D__POSIX_LIB__ -D__DARWIN_UNIX03=1
            -D__DARWIN_64_BIT_INO_T=1 -D__DARWIN_NON_CANCELABLE=1 -D__DARWIN_VERS_1050=1
            -Wno-int-conversion -D_FORTIFY_SOURCE=0 -D__PTHREAD_BUILDING_PTHREAD__=1 -D__PTHREAD_EXPOSE_INTERNALS__
            -DOS_ATOMIC_CONFIG_MEMORY_ORDER_DEPENDENCY=1""".split()
        flags += [*includes(root, "src/resolver private include ."), *PRIVATE,
                  "-include", str(chrooted)]

        def units(target):
            result = self.units("libpthread/libpthread.xcodeproj", target)
            for unit in result:
                if unit.source.suffix == ".c":
                    unit.flags.append("-std=gnu11")
            return result

        objects = self.b.compile("system_pthread", units("libsystem_pthread"), flags)
        self.member("system_pthread", objects, self.crash,
                    *aliases(root / "xcodescripts/pthread.aliases"),
                    version=self.pins["libpthread_version"])
        objects = self.b.compile("dyld_pthread", units("libpthread dyld"),
                                 [*flags, "-DVARIANT_DYLD=1", "-DVARIANT_STATIC=1"])
        self.b.archive("dyld_pthread", objects, self.b.obj / "dyld/libpthread.a")

    def system_malloc(self):
        root = self.src / "libmalloc"
        flags = """-std=gnu11 -Os -fno-common -momit-leaf-frame-pointer -DNDEBUG -D_FORTIFY_SOURCE=0
            -DOS_ATOMIC_CONFIG_MEMORY_ORDER_DEPENDENCY=1 -DOS_VARIANT_RESOLVED=1
            -DOS_VARIANT_NOTRESOLVED=1 -DOSATOMIC_USE_INLINED=1 -DOS_UNFAIR_LOCK_INLINE=1""".split()
        objects = self.b.compile(
            "system_malloc", self.units("libmalloc/libmalloc.xcodeproj", "libsystem_malloc"),
            [*flags, *includes(root, "include private resolver src"), *PRIVATE])
        self.member("system_malloc", objects, self.crash, version=self.pins["libmalloc_version"])

    # Libc

    LIBC = """-Os -fdollars-in-identifiers -fno-common -D__LIBC__ -D__DARWIN_UNIX03=1
        -D_FORTIFY_SOURCE=0""".split()
    # The standard behaviour, and the names of each other one the C library also has.
    NORMAL = ["-D__DARWIN_64_BIT_INO_T=1", "-D__DARWIN_NON_CANCELABLE=1", "-D__DARWIN_VERS_1050=1"]
    VARIANTS = {
        "CANCELABLE": (
            "creat sigcompat lockf nanosleep pause sleep termios usleep wait waitpid recv send system",
            [*NORMAL[:1], "-D__DARWIN_NON_CANCELABLE=0", NORMAL[2], "-DVARIANT_CANCELABLE"]),
        "DARWINEXTSN": (
            "popen fdopen fopen realpath", [*NORMAL, "-DVARIANT_DARWINEXTSN"]),
        "PRE1050": (
            "daemon", [*NORMAL[:2], "-D__DARWIN_VERS_1050=0", "-DVARIANT_PRE1050"]),
        "INODE32": (
            "fts getmntinfo glob nftw opendir readdir rewinddir scandir seekdir telldir scandir_b "
            "statx_np",
            ["-D__DARWIN_64_BIT_INO_T=0", *NORMAL[1:], "-DVARIANT_INODE32"]),
    }

    def libc_include(self):
        """The kernel's headers with the names of Libc's variants, as its own script makes them."""
        made = self.made / "libc"
        shutil.rmtree(made, ignore_errors=True)
        view = made / "view/include"
        shutil.copytree(self.sdk / "usr/include", view, ignore=shutil.ignore_patterns("c++"))
        shutil.copytree(self.sdk / "System/Library/Frameworks/System.framework/PrivateHeaders",
                        view, dirs_exist_ok=True)
        framework = made / "System.framework/Versions/B"
        self.b.run("system_c", "the variants' headers", [
            "perl", self.src / "Libc/xcodescripts/patch_headers_variants.pl", view, framework])
        return framework / "include"

    def system_c(self):
        root = self.src / "Libc"
        project = "Libc/Libc.xcodeproj"
        patched = self.libc_include()
        inside = includes(root, ". include gen locale locale/FreeBSD stdtime/FreeBSD darwin")
        kernel = [*OWN, "-isystem", str(patched), *PRIVATE]
        free = includes(root, "fbsdcompat gdtoa gdtoa/FreeBSD")
        with_free = ["-include", str(root / "fbsdcompat/_fbsd_compat_.h"), *free]
        groups = {
            "Base": [], "Platform": [], "FortifySource": [],
            "libsystem_c.dylib": [],
            "FreeBSD": with_free,
            "NetBSD": ["-include", str(root / "nbsdcompat/_nbsd_compat_.h"),
                       *includes(root, "nbsdcompat")],
            "TRE": ["-DHAVE_CONFIG_H", *includes(root, "regex/TRE regex/FreeBSD")],
        }
        units = []
        flags_of = {}
        for group, more in groups.items():
            for unit in self.units(project, group):
                name = unit.source.relative_to(root).as_posix()
                if name.startswith("i386/"):
                    continue
                own = list(unit.flags)
                if name == "gen/FreeBSD/daemon.c":
                    own.append("-DVARIANT_PRE1050")
                flags_of[name] = (own, more)
                units.append(Unit(unit.source, [*self.NORMAL, *self.c11(unit), *more, *own]))
        if not any(unit.source.parts[-3:-1] == ("x86_64", "gen") for unit in units):
            units += [Unit(path, []) for path in sorted((root / "x86_64/gen").glob("*.s"))]
        for names, settings in self.VARIANTS.values():
            wanted = set(names.split())
            for name, (own, more) in flags_of.items():
                path = pathlib.PurePath(name)
                if path.stem in wanted and path.suffix == ".c" and "exclave" not in name:
                    wanted.discard(path.stem)
                    own = [flag for flag in own if flag != "-DVARIANT_PRE1050"]
                    units.append(Unit(root / name, [
                        "-std=gnu11", *settings, "-DBUILDING_VARIANT", *(more or free), *own]))
            if wanted:
                self.b.fail("system_c", "variants", f"error: no file is called {sorted(wanted)}")
        # Only the variant has this one: the kernel's call is the standard behaviour.
        units.append(Unit(root / "sys/getgroups.c", [
            "-std=gnu11", *self.VARIANTS["DARWINEXTSN"][1], "-DBUILDING_VARIANT"]))
        objects = self.b.compile("system_c", units, [*self.LIBC, *inside, *kernel])
        self.member("system_c", objects, self.crash, version=self.pins["Libc_version"])

        # dyld's copy: a few files, compiled for a program that has no libSystem.
        wanted = set("""subsystem _libc_init gettimeofday arc4random closedir dirfd getcwd
            getpagesize nanosleep opendir readdir scandir sysctl sysctlbyname telldir usleep atexit
            exit heapsort merge qsort realpath bcopy strcat strdup strrchr""".split())
        units = []
        for unit in self.units(project, "libc_dyld"):
            name = unit.source.relative_to(root).as_posix()
            if unit.source.stem in wanted and unit.source.suffix == ".c" and not re.search(
                    "exclave|xlocale|NetBSD", name):
                wanted.discard(unit.source.stem)
                more = ["-include", str(root / "fbsdcompat/_fbsd_compat_.h")] if (
                    flags_of.get(name, ([], []))[1] == with_free) else []
                units.append(Unit(unit.source, ["-std=gnu11", *more, *unit.flags]))
        if wanted:
            self.b.fail("dyld_libc", "files", f"error: not in libc_dyld: {sorted(wanted)}")
        objects = self.b.compile("dyld_libc", units, [
            *self.LIBC, "-D__DARWIN_64_BIT_INO_T=1", "-D__DARWIN_VERS_1050=1",
            "-D__DARWIN_NON_CANCELABLE=0", "-ffreestanding", "-fno-stack-protector",
            "-fno-stack-check", "-DVARIANT_STATIC=1", "-DVARIANT_CANCELABLE=1",
            "-DVARIANT_DARWINEXTSN=1", *inside, *free, *kernel])
        self.b.archive("dyld_libc", objects, self.b.obj / "dyld/libc.a")

    @staticmethod
    def c11(unit):
        return ["-std=gnu11"] if unit.source.suffix == ".c" else []

    def system_darwin(self):
        root = self.src / "Libc"
        units = self.units("Libc/Libc.xcodeproj", "libsystem_darwin.dylib", ("libdarwin/variant.c",))
        # Headers of services Apple does not publish. The sources use no name of the first two, and
        # one of the third. The fourth describes a request that is never sent: the function behind
        # it is turned off by dirstat.c itself.
        made = self.made / "darwin"
        for name, text in {
            "os/transaction_private.h": "// No name of it is used.\n",
            "bsm/libbsm.h": "// No name of it is used.\n",
            "bootstrap_priv.h": "#include <servers/bootstrap.h>\n",
            "apfs/apfs_fsctl.h":
                "#include <stdint.h>\n"
                "struct apfs_dir_stats_ext { uint64_t flags, total_size, num_children; };\n"
                "#define APFS_DIR_STATS_FAST_PATH 0\n#define APFSIOC_GET_DIR_STATS_EXT 0\n",
        }.items():
            target = made / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(f"#pragma once\n{text}")
        # libdarwin/h has headers called stdio.h, stdlib.h and string.h, so it comes last.
        objects = self.b.compile("system_darwin", [*units, self.own("variant.c")], [
            "-std=gnu11", *self.LIBC, *self.NORMAL, "-D_LIBC_NO_FEATURE_VERIFICATION=1",
            "-DDARWIN_BUILDING_LIBSYSTEM_DARWIN=1", "-DOS_CRASH_ENABLE_EXPERIMENTAL_LIBTRACE=1",
            "-include", "string.h",
            *includes(root, "libdarwin . include gen locale locale/FreeBSD stdtime/FreeBSD darwin"),
            "-I", str(made), *PRIVATE, "-idirafter", str(root / "libdarwin/h")])
        self.member("system_darwin", objects, self.crash, version=self.pins["Libc_version"])

    def small_ones(self):
        """The members with a few files and no surprises."""
        collections = self.b.compile(
            "system_collections", self.units("Libc/Libc.xcodeproj", "libsystem_collections"),
            """-std=gnu11 -Os -fno-common -fstrict-aliasing -fno-exceptions
            -fvisibility=hidden""".split() + PRIVATE)
        self.member("system_collections", collections, version=self.pins["Libc_version"])

        blocks = self.b.compile(
            "system_blocks", self.units("libclosure/Blocks.xcodeproj", "Blocks-dynamic"),
            ["-Os", "-DHAVE_OBJC=0", "-DHAVE_UNWIND=1", "-fexceptions",
             *includes(self.src / "libclosure", "."), *PRIVATE])
        self.member("system_blocks", blocks, version=self.pins["libclosure_version"])

        macho_objects = self.b.compile(
            "macho", self.units("cctools/cctools.xcodeproj", "macho dynamic"),
            ["-Os", "-fno-common", "-fapplication-extension",
             *includes(self.src / "cctools", "include")])
        self.member("macho", macho_objects, "-Wl,-application_extension",
                    version=self.pins["cctools_version"])

        # Two requests of a file system Apple does not publish the header of. Only removefile sees it.
        apfs = self.made / "removefile/apfs"
        apfs.mkdir(parents=True, exist_ok=True)
        (apfs / "apfs_fsctl.h").write_text(
            "#pragma once\n// The kernel here has no APFS, and answers any such request with an error.\n"
            "#define APFS_CLEAR_PURGEABLE 0\n#define APFSIOC_MARK_PURGEABLE 0\n")
        removefile = self.b.compile(
            "removefile", self.units("removefile/removefile.xcodeproj", "removefile"),
            ["-Os", "-std=gnu11", *includes(self.src / "removefile", "."),
             *includes(self.made, "removefile"), *PRIVATE])
        self.member("removefile", removefile, version=self.pins["removefile_version"])

        copyfile = self.b.compile(
            "copyfile", self.units("copyfile/copyfile.xcodeproj", "copyfile"),
            ["-Os", "-std=gnu11", *includes(self.src / "copyfile", "."), *PRIVATE])
        self.member("copyfile", copyfile, version=self.pins["copyfile_version"])

    def system_info(self):
        root = self.src / "Libinfo"
        interfaces = self.made / "info"
        for name in """auth auth_unix clnt rpc rpc_msg svc svc_auth types xdr pmap_clnt pmap_prot
                pmap_rmt""".split():
            target = interfaces / f"rpc/{name}.h"
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(root / f"rpc.subproj/{name}.h", target)
        (interfaces / "rpcsvc").mkdir(exist_ok=True)
        for name in ("yp_prot", "ypclnt"):
            shutil.copyfile(root / f"nis.subproj/{name}.h", interfaces / f"rpcsvc/{name}.h")
        for name in ("yp", "yppasswd"):
            target = interfaces / f"rpcsvc/{name}.h"
            target.unlink(missing_ok=True)
            # rpcgen names the file it read in the header, so it reads one of this folder.
            shutil.copyfile(self.src / f"Librpcsvc/{name}.x", interfaces / f"{name}.x")
            self.b.run("system_info", f"{name}.h",
                       ["rpcgen", "-h", "-o", target, f"{name}.x"], cwd=interfaces)
        flags = """-Os -fblocks -fvisibility=hidden -DDEBUG=0 -D__DARWIN_NON_CANCELABLE=1
            -D__MigTypeCheck=1 -DINET6=1 -DCONFIG_MAC -DSYNTH_ROOTFS -std=gnu99""".split()
        folders = [*sorted(root.glob("*.subproj")), root / "Libinfo", interfaces]
        # The three left out ask OpenDirectory, launchd's configuration profiles and mDNSResponder.
        objects = self.b.compile(
            "system_info",
            self.units("Libinfo/Libinfo.xcodeproj", "Libinfo",
                       ("Libinfo/od_debug.c", "gen.subproj/configuration_profile.c",
                        "lookup.subproj/mdns_module.c")),
            [*flags, *(flag for folder in folders for flag in ("-I", str(folder))), *PRIVATE])
        self.member("system_info", objects, version=self.pins["Libinfo_version"])

    def dispatch(self):
        root = self.src / "libdispatch"
        messages = self.made / "dispatch"
        messages.mkdir(exist_ok=True)
        # protocol.defs is called by both sides, firehose.defs here, firehose_reply.defs is answered.
        units = []
        for name, users in {"protocol": "User Server", "firehose/firehose": "User",
                            "firehose/firehose_reply": "Server"}.items():
            stem = pathlib.PurePath(name).name
            if self.generate("dispatch", f"{stem}.defs", lambda: mig(
                    self.kernel, self.sdk,
                    [f"-I{root}", f"-I{root / 'src'}",
                     "-user", messages / f"{stem}User.c", "-server", messages / f"{stem}Server.c",
                     "-header", messages / f"{stem}.h", "-sheader", messages / f"{stem}Server.h",
                     root / f"src/{name}.defs"], self.b.llvm)):
                units += [Unit(messages / f"{stem}{user}.c", []) for user in users.split()]
        units += self.units("libdispatch/libdispatch.xcodeproj", "libdispatch")
        units.append(self.own("work_interval_instance.c"))
        for unit in units:
            suffix = unit.source.suffix
            # C++14 as in its project: later, an atomic number in a union has no default. The .mm
            # file calls a program's functions, and its own personality routine ends the program
            # when one throws. With exceptions LLVM would add a call of std::terminate that is never
            # reached, and with it a need of libc++abi. The tables that name the routine are kept.
            unit.flags += (["-std=gnu++14", "-fno-exceptions"] if suffix == ".cpp" else
                           ["-std=gnu++14", "-fno-exceptions", "-funwind-tables"]
                           if suffix == ".mm" else
                           ["-std=gnu11"] if suffix in (".c", ".m") else [])
            # These two read a priority with the functions the kernel's header keeps for libpthread.
            if unit.source.name in ("mach.c", "queue.c"):
                unit.flags.append("-D__PTHREAD_EXPOSE_INTERNALS__")
        flags = """-Os -fblocks -fno-common -fvisibility=hidden -DDISPATCH_USE_DTRACE=0
            -DDISPATCH_SEND_ACTIVITY_IN_MSGV=0 -DHAVE_DYLD_IS_MEMORY_IMMUTABLE=0
            -DPTHREAD_WQ_QUANTUM_EXPIRY_NARROW=0 -DOS_ATOMIC_CONFIG_MEMORY_ORDER_DEPENDENCY=1
            -include mach/mach_time_private.h -include sys/kdebug_private.h
            -include sys/proc_info_private.h -include work_interval_instance.h""".split()
        objects = self.b.compile("dispatch", units, [
            *flags, "-I", str(messages), *includes(root, ". src src/firehose private"),
            *PRIVATE])
        self.member("dispatch", objects, self.crash,
                    *aliases(root / "xcodeconfig/libdispatch.aliases", "_"),
                    # Each of its classes has its functions right behind it, which only this order makes so.
                    f"-Wl,-order_file,{root / 'xcodeconfig/libdispatch.order'}",
                    version=self.pins["libdispatch_version"])

    def system_m(self):
        """openlibm, with this folder's own fenv.h and classification functions: openlibm's have
        other values than macOS's headers."""
        root = self.src / "openlibm"
        files = {}
        # What amd64 has in assembler replaces the C file of the same name.
        for folder in ("amd64", "ld80", "src", "bsdsrc"):
            text = re.sub(r"#[^\n]*", "", (root / folder / "Make.files").read_text())
            for name in re.findall(r"[\w.]+\.[cS]\b", text):
                files.setdefault(pathlib.PurePath(name).stem, root / folder / name)
        for name in "fenv s_fpclassify s_isfinite s_isnormal s_signbit".split():
            files.pop(name)
        flags = ["-O3", "-fno-builtin", "-fno-strict-aliasing", "-fPIC", "-D__BSD_VISIBLE",
                 *includes(root, ". include amd64 src ld80")]
        units = [Unit(path, ["-std=c99", "-fno-gnu89-inline"] if path.suffix == ".c"
                      else ["-DASSEMBLER"]) for path in files.values()]
        objects = self.b.compile("system_m", units, flags)
        objects += self.b.compile("system_m_own", [self.own("fenv.c"), self.own("math.c")],
                                  ["-O2", "-std=gnu17", "-fno-builtin", "-frounding-math"])
        self.member("system_m", objects, version=self.pins["openlibm_version"])

    def services(self):
        """The members Apple does not publish: this folder's own (lib/). One has the cryptography, and
        the others say that the service is not there."""
        flags = ["-Os", "-std=gnu17", "-fblocks", "-fno-common", *PRIVATE]
        for name, sources in {
            "xpc": "xpc.c",
            "system_trace": "trace.c",
            "system_sanitizers": "sanitizers.c",
            "system_sandbox": "sandbox.c",
            "system_configuration": "configuration.c",
            "system_notify": "notify.c",
            "system_asl": "asl.c",
        }.items():
            units = [self.own(source) for source in sources.split()]
            if name == "system_asl":
                root = self.src / "Libc"
                units.append(Unit(root / "gen/oldsyslog.c",
                                  [*self.LIBC, *self.NORMAL, *includes(root, ". include gen")]))
            self.member(name, self.b.compile(name, units, flags))
        self.member("corecrypto", self.b.compile("corecrypto", self.crypto(), flags))

    def crypto(self):
        """The layer with the names of Apple's library, and the digests of BearSSL that it calls."""
        root = self.src / "bearssl"
        # dyld has none of the C library's functions that check how long a copy is.
        own = ["-I", str(root / "inc"), "-D_FORTIFY_SOURCE=0"]
        return [self.own("crypto.c", *own)] + [
            Unit(root / "src" / name, [*own, "-I", str(root / "src"), "-DBR_SSE2=0"])
            for name in ("hash/sha1.c", "hash/sha2small.c", "hash/sha2big.c", "codec/dec32be.c",
                         "codec/enc32be.c", "codec/dec64be.c", "codec/enc64be.c")]

    # dyld

    def dyld_flags(self, *more):
        root = self.src / "dyld"
        return [
            *"""-Os -fblocks -fno-stack-protector -fno-stack-check
            -D_LIBCPP_HARDENING_MODE=_LIBCPP_HARDENING_MODE_NONE -DINTERNAL_BUILD=0
            -DTARGET_OS_EXCLAVEKIT=0 -D__APPLE_API_PRIVATE=1""".split(), *more,
            "-I", str(self.made / "dyld"),
            *includes(root, "dyld common mach_o lsl libdyld include/mach-o cache_builder other-tools"),
            "-I", str(self.sdk / "internal"), "-I", str(self.src / "Libc"), *PRIVATE]

    CXX20 = ["-std=c++20", "-fno-exceptions", "-fno-rtti"]
    # Headers a file uses and does not name, and a name the SDK's headers no longer have.
    DYLD_OWN = {
        "FileManager.cpp": ["-include", "sys/fsgetpath_private.h"],
        "DyldProcessConfig.cpp": ["-include", "fcntl.h", "-DPLATFORM_IOSMAC=PLATFORM_MACCATALYST"],
    }

    def dyld_units(self, target):
        units = self.units("dyld/dyld.xcodeproj", target)
        for unit in units:
            if unit.source.suffix == ".cpp":
                unit.flags += self.CXX20 + self.DYLD_OWN.get(unit.source.name, [])
        return units

    def dyld_generated(self):
        made = self.made / "dyld"
        made.mkdir(exist_ok=True)
        self.b.run("dyld", "dyld_cache_config.h", [
            "sh", self.src / "dyld/build-scripts/generate-cache-config-header.sh"],
            env={"ARM_SDK": str(self.sdk), "DERIVED_FILE_DIR": str(made)})
        # A file one dyld wrote is read by another only if both lay these types out alike.
        layout = self.here / "lib/dyld_layout.cpp"
        log = self.b.log_folder / "dyld_layout.log"
        log.unlink(missing_ok=True)
        self.b.run("dyld_layout", "the layout of prebuilt loaders", [
            *(part for part in self.b.compiler(layout) if part != self.b.ccache),
            *self.dyld_flags("-DBUILDING_DYLD=1", "-DDYLD_VERSION=" + self.pins["dyld_version"]),
            *self.CXX20, "-Xclang", "-fdump-record-layouts", "-fsyntax-only", layout])
        text = log.read_text() if log.exists() else ""
        wanted = ("dyld4::PrebuiltLoader", "dyld4::PrebuiltLoaderSet", "dyld4::ObjCBinaryInfo",
                  "dyld4::Loader::DylibPatch", "dyld4::Loader::FileValidationInfo",
                  "mach_o::LinkedDylibAttributes")
        kept = []
        for record in text.split("*** Dumping AST Record Layout")[1:]:
            first = record.strip().splitlines()[0]
            if any(first.endswith(f" {name}") for name in wanted) or "MapView<" in first:
                kept.append(record.strip())
        for name in wanted:
            if not any(record.splitlines()[0].endswith(f" {name}") for record in kept):
                self.b.fail("dyld", "PrebuiltLoader_version.h", f"error: no layout of {name}")
        # The records are most of the log and say nothing when they were read.
        if kept:
            log.unlink()
        version = hashlib.sha256("\n".join(sorted(kept)).encode()).hexdigest()[:8]
        (made / "PrebuiltLoader_version.h").write_text(
            f"#define PREBUILTLOADER_VERSION 0x{version}\n")

    def dyld(self):
        self.dyld_generated()
        reader = self.b.compile("mach_o", self.dyld_units("libmach_o"), self.dyld_flags(
            "-DBUILDING_LIBMACHO=1", "-fvisibility=hidden", "-fvisibility-inlines-hidden",
            "-fno-common"))
        self.mach_o = str(self.b.archive("mach_o", reader, self.b.obj / "libmach_o.a"))

        abort = Unit(self.src / "llvm/libcxx/src/verbose_abort.cpp", self.CXX20)
        release = [int(part) for part in f"{self.b.macos}.0.0".split(".")[:3]]
        number = release[0] << 16 | release[1] << 8 | release[2]
        available = self.own("availability.c", "-std=gnu17", f"-DDSX_MACOS_VERSION={number:#x}")
        objects = self.b.compile("system_dyld", [*self.dyld_units("libdyld.dylib"), abort, available],
                                 self.dyld_flags("-DBUILDING_LIBDYLD=1"))
        self.member("dyld", objects, self.mach_o, self.crash, "-Wl,-dead_strip",
                    "-Wl,-unexported_symbol,__ZNSt3*", version=self.pins["dyld_version"])

        # The program /usr/lib/dyld, which has everything it calls in itself.
        dyld = self.b.compile("dyld", self.dyld_units("dyld-mighty"), self.dyld_flags(
            "-DBUILDING_DYLD=1", "-DDYLD_VERSION=" + self.pins["dyld_version"]))
        dyld += self.b.compile("dyld_own", [
            self.own("dyld_policy.c", "-std=gnu17"), *self.crypto(),
            self.own("dyld_allocator.cpp", *self.CXX20)],
            self.dyld_flags("-DBUILDING_DYLD=1", "-fno-builtin"))
        library = self.b.compile(
            "dyld_c++", [Unit(self.src / f"llvm/libcxx/src/{name}.cpp", [])
                         for name in ("string", "functional")],
            [*self.cxx_flags(), "-fno-exceptions", "-fno-stack-protector"])
        self.b.archive("dyld_c++", library, self.b.obj / "dyld/libc++.a")
        archives = [self.mach_o, self.crash, str(self.b.obj / "libcompiler_rt.a")]
        archives += [str(self.b.obj / f"dyld/lib{name}.a")
                     for name in ("syscall", "platform", "pthread", "c", "c++")]
        program = self.b.obj / "dyld/dyld"
        if self.b.link("dyld", dyld, program, [
                "-Wl,-e,__dyld_start", "-Wl,-pie", "-Wl,-pagezero_size,0", "-Wl,-dead_strip",
                "-Wl,-headerpad,0x1000", "-Wl,-undefined,error",
                "-Wl,-exported_symbol,__dyld_start", "-Wl,-exported_symbol,_lldb_image_notifier",
                "-Wl,-exported_symbol,_dyld_all_image_infos", *archives]):
            # lld makes programs and libraries, and dyld is a third kind.
            self.generate("dyld", "the kind of file", lambda: macho.to_dylinker(
                program, self.b.root / "usr/lib/dyld"))

    # What is linked against libSystem

    def undefined(self, library):
        """The names a library may leave to run time, each with its reason (undefined.txt)."""
        result = []
        for line in (self.here / "undefined.txt").read_text().splitlines():
            parts = line.split("#")[0].split()
            if parts and parts[0] == library:
                result.append(f"-Wl,-U,{parts[1]}")
        return result

    def final(self, name, objects, install, arguments, version="1"):
        """A library as it is run. If a name is missing, that is reported, and the library is still
        made so that what comes after it is linked too."""
        arguments = [*arguments, *self.undefined(name)]
        if not self.b.dylib(name, objects, self.b.root, install,
                            ["-Wl,-undefined,error", *arguments], version):
            # An alias of a name that did not compile is an error of its own.
            self.b.dylib(name, objects, self.b.root, install, [
                ANY_NAME, *(part for part in arguments if not part.startswith("-Wl,-alias,"))],
                version)

    def umbrella(self):
        first = {name: str(self.b.first) + f"{SYSTEM}/lib{name}.dylib" for name in self.members}
        for name, (objects, arguments, version) in self.members.items():
            others = [path for other, path in first.items()
                      if other != name and pathlib.Path(path).exists()]
            if name == "dispatch":
                others.append(str(self.b.first) + "/usr/lib/libobjc.A.dylib")
            self.final(name, objects, f"{SYSTEM}/lib{name}.dylib",
                       [*arguments, "-Wl,-umbrella,System", "-Wl,-dead_strip_dylibs", *others],
                       version)

        # libSystem itself: what starts the members, and all of them under one name.
        config = self.made / "system"
        config.mkdir(exist_ok=True)
        (config / "config.h").write_text(
            "".join(f"#define HAVE_{name.upper()} 1\n" for name in sorted(self.members)))
        objects = self.b.compile(
            "System", [Unit(self.src / "Libsystem" / name, [])
                       for name in ("init.c", "CompatibilityHacks.c")],
            ["-Os", "-std=gnu11", "-DCURRENT_VARIANT_normal=1", "-include", str(config / "config.h"),
             *PRIVATE])
        exported = [f"-Wl,-reexport_library,{self.b.root}{SYSTEM}/lib{name}.dylib"
                    for name in self.members]
        self.final("System", objects, "/usr/lib/libSystem.B.dylib", exported,
                   self.pins["Libsystem_version"])

    def above(self):
        """The libraries over libSystem, and the first program."""
        tree = f"-Wl,-syslibroot,{self.b.root}"
        system = str(self.b.root / "usr/lib/libSystem.B.dylib")
        self.final("c++abi", self.cxxabi_objects, "/usr/lib/libc++abi.dylib",
                   [tree, self.crash, system], self.pins["llvm_version"])
        abi = str(self.b.root / "usr/lib/libc++abi.dylib")
        self.final("c++", self.cxx_objects, "/usr/lib/libc++.1.dylib",
                   [tree, self.crash, f"-Wl,-reexport_library,{abi}", system],
                   self.pins["llvm_version"])
        cxx = str(self.b.root / "usr/lib/libc++.1.dylib")
        self.final("objc", self.objc_objects, "/usr/lib/libobjc.A.dylib",
                   [tree, *self.objc_link, abi, cxx, system], self.pins["objc4_version"])
        hello = self.b.compile("hello", [Unit(self.here / "hello/hello.c", [])], ["-Os"])
        self.b.link("hello", hello, self.b.root / "hello",
                    [tree, "-Wl,-undefined,error", system])
        # The kernel's folder fetched HFS Plus, and its headers name each other as those of a folder hfs.
        headers = self.made / "headers"
        headers.mkdir(exist_ok=True)
        if not (headers / "hfs").is_symlink():
            (headers / "hfs").symlink_to(self.kernel / "hfs/core")
        init = self.b.compile("init", [Unit(self.here / "init/init.c", ["-std=gnu17"])],
                              ["-Os", "-I", str(headers), *PRIVATE])
        self.b.link("init", init, self.b.root / "sbin/launchd",
                    [tree, "-Wl,-undefined,error", system])
        self.generate("shells", "protocol.h", self.protocol)
        shells = self.b.compile("shells", [Unit(self.here / "init/shells.c", ["-std=gnu17"])],
                                ["-Os", "-I", str(self.made / "protocol")])
        self.b.link("shells", shells, self.b.root / "usr/libexec/dsg-shells",
                    [tree, "-Wl,-undefined,error", system])
        halt = self.b.compile("halt", [Unit(self.here / "init/halt.c", ["-std=gnu17"])], ["-Os"])
        self.b.link("halt", halt, self.b.root / "sbin/halt", [tree, "-Wl,-undefined,error", system])
        for name in ("reboot", "shutdown"):
            (self.b.root / "sbin" / name).unlink(missing_ok=True)
            (self.b.root / "sbin" / name).symlink_to("halt")
        user = self.b.compile("user", [Unit(self.here / f"init/{name}.c", ["-std=gnu17"])
                                       for name in ("user", "accounts", "password")], ["-Os", *PRIVATE])
        self.b.link("user", user, self.b.root / "usr/libexec/dsg-user",
                    [tree, "-Wl,-undefined,error", system])
        login = self.b.compile("login", [Unit(self.here / f"init/{name}.c", ["-std=gnu17"])
                                         for name in ("login", "accounts", "password")], ["-Os", *PRIVATE])
        # Three files, as each has the rights of root by its own mode.
        for name in ("login", "su", "passwd"):
            self.b.link("login", login, self.b.root / "usr/bin" / name, [tree, "-Wl,-undefined,error", system])

    def protocol(self):
        """The messages of the host's service and its terminals, from their definitions."""
        repository = self.here.parent.parent.parent
        made = self.made / "protocol"
        made.mkdir(exist_ok=True)
        done = subprocess.run([
            sys.executable, str(self.here.parent / "protocol/c_codec.py"), str(made / "protocol.h"),
            f"{self.here.parent / 'protocol/guest.proto'}:Envelope,Hello,OpenShell,ShellOpened,ShellNotOpened",
            f"{repository / 'dsx/protocol/host_api.proto'}:Envelope,ShellInput,ShellResize,ShellOutput,"
            "ShellExited,ShellInputTaken",
        ], text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if done.returncode:
            raise RuntimeError(f"error: {done.stdout.strip()}")

    def objc(self):
        root = self.src / "objc4"
        flags = """-Os -momit-leaf-frame-pointer -fobjc-legacy-dispatch
            -fdollars-in-identifiers -fno-objc-convert-messages-to-runtime-calls -fvisibility=hidden
            -fvisibility-inlines-hidden -fno-common -fstrict-aliasing
            -DOS_OBJECT_USE_OBJC=0 -DNDEBUG=1 -D_LIBCPP_VISIBLE= -DOBJC_WITHOUT_DELAY_INIT=1
            """.split()
        # LLVM's ptrauth.h does not have these. They sign pointers, which x86_64 does not do.
        flags += [f"-D__ptrauth_{name}=" for name in (
            "objc_method_list_imp", "objc_method_list_pointer", "objc_sel", "cxx_vtable_pointer")]
        flags += ["-Dptrauth_function_pointer_type_discriminator(type)=0",
                  "-Dptrauth_key_method_list_pointer=ptrauth_key_process_dependent_data"]
        # The one left out is the whole library for a 32-bit system that has none.
        units = self.units("objc4/objc.xcodeproj", "objc", ("runtime/dummy-library-mac-i386.c",))
        for unit in units:
            suffix = unit.source.suffix
            if suffix in (".mm", ".cpp"):
                more = ["-std=gnu++20", "-fno-rtti"]
                if "-fexceptions" not in unit.flags:
                    more.append("-fno-exceptions")
                unit.flags = [*more, *unit.flags]
            elif suffix in (".c", ".m"):
                unit.flags = ["-std=gnu17", *unit.flags]
        self.objc_objects = self.b.compile(
            "objc", units, [*flags, *includes(root, "runtime"), *PRIVATE])
        self.objc_link = [
            self.crash, "-Wl,-init_offsets", "-Wl,-sectalign,__DATA,__objc_data,0x1000",
            f"-Wl,-unexported_symbols_list,{root / 'unexported_symbols'}"]
        self.b.dylib("objc", self.objc_objects, self.b.first, "/usr/lib/libobjc.A.dylib",
                     [ANY_NAME, *self.objc_link])

    def make(self):
        for folder in (self.b.first, self.b.root):
            shutil.rmtree(folder, ignore_errors=True)
        os.makedirs(self.b.root)
        for step in (self.crash_info, self.compiler_rt, self.unwind, self.cxxabi, self.cxx,
                     self.system_kernel, self.system_platform, self.system_pthread,
                     self.system_malloc, self.system_c, self.system_darwin, self.small_ones,
                     self.system_info, self.dispatch, self.system_m, self.services, self.dyld,
                     self.objc, self.umbrella, self.above):
            # One library whose sources are not as expected does not hide what the others say.
            self.generate("build", step.__name__, step)
