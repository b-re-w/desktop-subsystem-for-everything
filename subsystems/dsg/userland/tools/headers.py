# SPDX-License-Identifier: Apache-2.0
"""Makes the headers user space is compiled against, from Apple's published sources alone.

Apple installs them from some twenty projects, each with its own script. This does what those
scripts do, for macOS on x86_64, into one folder with an SDK's layout:

    usr/include                 what the projects install, public and private
    usr/local/include           this folder's own headers for what Apple does not publish
    System/Library/Frameworks/System.framework/PrivateHeaders
                                the kernel's headers that also include their private part
    internal                    what only libsystem_kernel is compiled with

Apple's corecrypto headers are never taken: their licence does not allow it.
"""

import concurrent.futures
import os
import pathlib
import re
import shutil
import subprocess
import sys
import traceback

# What the kernel's build leaves out of the headers it installs for programs (makedefs/MakeInc.def).
KERNEL_ONLY = (
    [f"-U{name}_PRIVATE" for name in (
        "MACH_KERNEL", "BSD_KERNEL", "IOKIT_KERNEL", "LIBKERN_KERNEL", "LIBSA_KERNEL",
        "PEXPERT_KERNEL", "XNU_KERNEL", "KERNEL")]
    + ["-UKERNEL", "-DPRIVATE", "-UDRIVERKIT", "-UEXCLAVEKIT", "-UEXCLAVECORE", "-U_OPEN_SOURCE_",
       "-U__OPEN_SOURCE__", "-USCHED_TEST_HARNESS", "-DXNU_PLATFORM_MacOSX"]
    + [f"-UXNU_PLATFORM_{name}" for name in ("iPhoneOS", "AppleTVOS", "WatchOS", "BridgeOS")]
)

BSD = "sys net netinet netinet6 miscfs nfs uuid dev bsm security vm libkern crypto skywalk machine i386"
KERN = """exc_guard exc_resource kern_cdata kcdata arithmetic_128 block_hint cambria_layout cs_blobs
    debug panic_call ecc llc_error lock_stat monotonic remote_time restartable stackshot_kpi
    telemetry trustcache turnstile socd_client kcdata_private"""

# The interfaces mig makes a header of, and those libsystem_kernel has another header for.
MIG = """clock clock_priv clock_reply exc host_priv host_security mach_eventlink mach_host mach_port
    mach_voucher memory_entry processor processor_set task thread_act vm_map mach_vm"""
MIG_INTERNAL = "mach_port mach_vm task thread_act vm_map"
DEFS = """clock_types mach_types std_types audit_triggers clock clock_priv clock_reply
    doubleagent_mig exc host_notify_reply host_priv host_security mach_exc mach_host mach_port
    mach_vm mach_voucher mach_voucher_attr_control memory_entry memory_error_notification notify
    processor processor_set task task_access telemetry_notification thread_act vm_map"""

AVAILABILITY = """Availability AvailabilityInternal AvailabilityInternalLegacy
    AvailabilityInternalPrivate AvailabilityMacros AvailabilityProhibitedInternal
    AvailabilityVersions"""

LIBC_FLAT = {
    "darwin": "libc_private.h libc_hooks.h subsystem.h _libc_init.h",
    "gen": "utmpx_thread.h thread_stack_pcs.h get_compat.h execinfo.h",
    "nls/FreeBSD": "msgcat.h",
    "libdarwin/h": "dirstat.h",
    "stdtime/FreeBSD": "tzfile.h",
    "include/FreeBSD": "nl_types.h",
    "include/NetBSD": "utmpx.h",
}

# One file each, from the top of a project.
PROJECTS = {
    "libclosure": "Block.h Block_private.h",
    "copyfile": "copyfile.h copyfile_private.h xattr_flags.h xattr_properties.h",
    "removefile": "removefile.h checkint.h",
    "Libnotify": "notify.h notify_keys.h notify_private.h",
    "libutil": "libutil.h mntopts.h wipefs.h",
    "libresolv": "resolv.h resolv_mt.h nameser.h dns.h dns_util.h",
    "CarbonHeaders": "ConditionalMacros.h MacTypes.h Endian.h MacErrors.h",
}

OBJC_PUBLIC = "message objc-api objc-auto objc-exception objc-sync objc runtime NSObjCRuntime NSObject"
OBJC_PRIVATE = """hashtable hashtable2 maptable objc-abi objc-block-trampolines objc-class objc-gdb
    objc-internal objc-runtime NSObject-internal"""

# What macos_version is not enough to compile without, as it is in Apple's own SDK. The names are
# used by the sources above and the file that should have them was published without.
NEWER = {
    "AvailabilityInternal.h": """
#ifndef __API_AVAILABLE_PLATFORM_xros
#define __API_AVAILABLE_PLATFORM_xros(x) visionos,introduced=x
#define __API_DEPRECATED_PLATFORM_xros(x,y) visionos,introduced=x,deprecated=y
#define __API_OBSOLETED_PLATFORM_xros(x,y,z) visionos,introduced=x,deprecated=y,obsoleted=z
#define __API_UNAVAILABLE_PLATFORM_xros visionos,unavailable
#endif
""",
    "mach-o/dyld_version_defines.h": """
#ifndef DYLD_MACOSX_VERSION_15_4
#define DYLD_MACOSX_VERSION_15_4 0x000f0400
#endif
""",
}

LIBCXX = {
    "_LIBCPP_ABI_VERSION": "1",
    "_LIBCPP_ABI_NAMESPACE": "__1",
    "_LIBCPP_HAS_THREADS": "1",
    "_LIBCPP_HAS_MONOTONIC_CLOCK": "1",
    "_LIBCPP_HAS_TERMINAL": "1",
    "_LIBCPP_HAS_FILESYSTEM": "1",
    "_LIBCPP_HAS_RANDOM_DEVICE": "1",
    "_LIBCPP_HAS_LOCALIZATION": "1",
    "_LIBCPP_HAS_UNICODE": "1",
    "_LIBCPP_HAS_WIDE_CHARACTERS": "1",
    "_LIBCPP_PSTL_BACKEND_STD_THREAD": "1",
    "_LIBCPP_HARDENING_MODE_DEFAULT": "2",
}


def words(text):
    return text.split()


def probes(source, target):
    """The header dtrace makes of a provider's description, for a build without dtrace: each probe
    is a macro that does nothing, and says it is not watched."""
    text = re.sub(r"/\*.*?\*/|//[^\n]*", "", source.read_text(), flags=re.S)
    text = re.sub(r"^\s*#.*$", "", text, flags=re.M)
    lines = [f"// Made from {source.name}. No probe is compiled in.", "#pragma once"]
    for provider, body in re.findall(r"\bprovider\s+(\w+)\s*\{(.*?)\n\s*\}\s*;", text, flags=re.S):
        for name, arguments in re.findall(r"\bprobe\s+(\w+)\s*\((.*?)\)\s*;", body, flags=re.S):
            arguments = arguments.strip()
            count = 0 if arguments in ("", "void") else arguments.count(",") + 1
            macro = f"{provider}_{name.replace('__', '_')}".upper()
            taken = ", ".join(f"arg{number}" for number in range(count))
            used = "".join(f" (void)(arg{number});" for number in range(count))
            lines.append(f"#define {macro}({taken}) do {{{used} }} while (0)")
            lines.append(f"#define {macro}_ENABLED() (0)")
    if len(lines) == 2:
        raise ValueError(f"{source} has no probe")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("\n".join(lines) + "\n")


def mig(kernel, sdk, arguments, llvm):
    """Runs the kernel folder's mig, with this SDK in front of its preprocessor."""
    wrapper = sdk.parent / "migcc"
    if not wrapper.exists():
        wrapper.write_text(
            "#!/usr/bin/env bash\n"
            f'exec "{llvm}/clang" -nostdinc -I"{sdk}/usr/include" "$@"\n')
        wrapper.chmod(0o755)
    done = subprocess.run(
        [str(kernel / "bin/mig"), "-novouchers", "-arch", "i386", "-cc", str(wrapper),
         *map(str, arguments)],
        env={**os.environ, "MIGCC": str(wrapper), "MIGCOM": str(kernel / "bin/migcom")},
        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if done.returncode:
        raise RuntimeError(f"mig {arguments[-1]}: error: {done.stdout.strip()}")


class Headers:
    def __init__(self, here, src, sdk, kernel, llvm, jobs):
        self.here = here
        self.src = src
        self.sdk = sdk
        self.kernel = kernel
        self.llvm = llvm
        self.jobs = jobs
        self.include = sdk / "usr/include"
        self.derived = sdk.parent / "sdk-derived"

    def copy(self, source, target):
        target.parent.mkdir(parents=True, exist_ok=True)
        target.unlink(missing_ok=True)
        shutil.copyfile(source, target)

    def flat(self, folder, names, into=""):
        for name in names:
            self.copy(self.src / folder / name, self.include / into / name)

    def tree(self, folder, into="", root=None):
        """The headers of a folder, each under the same path. Later ones replace earlier ones."""
        source = self.src / folder
        found = [path for path in source.rglob("*") if path.suffix in (".h", ".modulemap", ".inc")]
        if not found:
            raise FileNotFoundError(f"{source} has no headers")
        for path in found:
            relative = path.relative_to(source)
            if "corecrypto" not in relative.parts:
                self.copy(path, (root or self.include) / into / relative)

    def unifdef(self, files, flags):
        """Takes out of each file what is not for programs, in place."""

        def one(path):
            done = subprocess.run(
                ["unifdef", "-m", *flags, str(path)], capture_output=True, text=True)
            # 1 says that the file changed.
            if done.returncode > 1:
                raise RuntimeError(f"unifdef {path}: {done.stderr}")

        with concurrent.futures.ThreadPoolExecutor(self.jobs) as pool:
            list(pool.map(one, files))

    def replace(self, name, before, after):
        path = self.include / name
        text = path.read_text()
        if text.count(before) != 1:
            raise RuntimeError(f"{name} has {text.count(before)} times: {before}")
        path.write_text(text.replace(before, after))

    # The steps, in the order the later ones need

    def availability(self):
        """The kernel's folder made these with Apple's own generator."""
        made = self.kernel / "sdk/usr/include"
        for name in words(AVAILABILITY):
            self.copy(made / f"{name}.h", self.include / f"{name}.h")
        self.copy(made / "TargetConditionals.h", self.include / "TargetConditionals.h")
        self.copy(made / "os/availability.h", self.include / "os/availability.h")
        self.copy(made / "VersionMap.h", self.include / "dyld/VersionMap.h")
        self.copy(made / "dyld_version_defines.h", self.include / "mach-o/dyld_version_defines.h")
        generator = self.kernel / "sdk/usr/local/libexec/availability.pl"
        template = self.kernel / "availability/templates/for_dyld_priv.inc"
        target = self.include / "dyld/for_dyld_priv.inc"
        subprocess.run(
            [sys.executable, generator, "--preprocess", template, target],
            check=True)
        for name, more in NEWER.items():
            with open(self.include / name, "a") as file:
                file.write(more)

    def xnu(self):
        self.tree("xnu/EXTERNAL_HEADERS")
        # The compiler has these itself, and the availability headers of the kernel's tree are of
        # another release.
        for name in "stdatomic stdarg stdbool stddef".split():
            (self.include / f"{name}.h").unlink(missing_ok=True)
        self.availability()
        for name in words(BSD):
            self.tree(f"xnu/bsd/{name}", name)
        for path in (self.include / "skywalk").rglob("*.h"):
            if path.parent.name != "skywalk":
                self.copy(path, self.include / "skywalk" / path.name)
        self.tree("xnu/bsd/i386", "machine")
        self.flat("xnu/bsd/pthread",
                  ["bsdthread_private.h", "priority_private.h", "workqueue_syscalls.h"], "pthread")
        for name in "mach mach_debug device i386 machine voucher bank".split():
            self.tree(f"xnu/osfmk/{name}", name)
        for name in ("i386", "x86_64"):
            source = self.src / f"xnu/osfmk/{name}/asm.h"
            if source.exists():
                self.copy(source, self.include / f"mach/{name}/asm.h")
        self.flat("xnu/osfmk/kern", [f"{name}.h" for name in words(KERN)], "kern")
        self.tree("xnu/libkern/libkern", "libkern")
        self.tree("xnu/libkern/os", "os")
        self.tree("xnu/libkern/firehose", "firehose")
        self.tree("xnu/iokit/IOKit", "IOKit")
        self.tree("xnu/libsyscall/mach/mach", "mach")
        self.tree("xnu/libsyscall/mach/servers", "servers")
        self.tree("xnu/libsyscall/os", "os")
        self.tree("xnu/libsyscall/wrappers/libproc")
        for folder in ("xnu/libsyscall/wrappers", "xnu/libsyscall/wrappers/spawn"):
            self.flat(folder, [path.name for path in (self.src / folder).glob("*.h")])

        made = self.derived / "syscall"
        made.mkdir(parents=True, exist_ok=True)
        bsd = self.src / "xnu/bsd"
        subprocess.run(
            ["bash", bsd / "kern/makesyscalls.sh", bsd / "kern/syscalls.master", "header"],
            cwd=made, check=True, stdout=subprocess.DEVNULL)
        self.copy(made / "syscall.h", self.include / "sys/syscall.h")
        subprocess.run(
            ["bash", bsd / "sys/make_symbol_aliasing.sh", self.kernel / "sdk",
             self.include / "sys/_symbol_aliasing.h"], check=True)
        subprocess.run(
            ["bash", bsd / "sys/make_posix_availability.sh",
             self.include / "sys/_posix_availability.h"], check=True)

        # The two folders differ only in the headers that ask for MODULES_SUPPORTED: in the
        # framework's, a public header includes its private one.
        private = self.sdk / "System/Library/Frameworks/System.framework/PrivateHeaders"
        framework = []
        for path in self.include.rglob("*.h"):
            if b"MODULES_SUPPORTED" in path.read_bytes():
                target = private / path.relative_to(self.include)
                self.copy(path, target)
                framework.append(target)
        self.unifdef(framework, [*KERNEL_ONLY, "-UMODULES_SUPPORTED"])
        self.unifdef(list(self.include.rglob("*.h")), [*KERNEL_ONLY, "-DMODULES_SUPPORTED"])
        for name in words(DEFS):
            self.copy(self.src / f"xnu/osfmk/mach/{name}.defs", self.include / f"mach/{name}.defs")
        self.copy(self.src / "xnu/osfmk/mach/machine/machine_types.defs",
                  self.include / "mach/machine/machine_types.defs")

    def interfaces(self):
        """The headers mig makes of the kernel's message interfaces."""
        library = self.src / "xnu/libsyscall"
        osfmk = f"-I{self.src / 'xnu/osfmk'}"
        mig(self.kernel, self.sdk,
            [osfmk, "-header", self.include / "servers/netname.h",
             library / "mach/servers/netname.defs"], self.llvm)
        for name in words(MIG):
            target = self.include / f"mach/{name}.h"
            mig(self.kernel, self.sdk,
                [osfmk, "-DLIBSYSCALL_INTERFACE", "-header", target, library / f"mach/{name}.defs"],
                self.llvm)
            done = subprocess.run(
                ["awk", "-f", library / "xcodescripts/filter_mig.awk",
                 library / "mach/add_attributes_to_mig.txt", target],
                check=True, stdout=subprocess.PIPE)
            target.write_bytes(done.stdout)
        internal = self.sdk / "internal/mach"
        internal.mkdir(parents=True, exist_ok=True)
        for name in words(MIG_INTERNAL):
            mig(self.kernel, self.sdk,
                [osfmk, "-header", internal / f"{name}_internal.h", library / f"mach/{name}.defs"],
                self.llvm)

    def libc(self):
        source = self.src / "Libc"
        environment = {
            **os.environ, "SRCROOT": str(source), "ARCHS": "x86_64",
            "VARIANT_PLATFORM_NAME": "macosx", "DERIVED_FILES_DIR": str(self.derived / "libc"),
        }
        script = source / "xcodescripts/generate_features.pl"
        flags = subprocess.run(
            ["perl", script, "--unifdef"], env=environment, check=True, text=True,
            stdout=subprocess.PIPE).stdout.split()
        subprocess.run(["perl", script], env=environment, check=True, stdout=subprocess.DEVNULL)

        stage = self.derived / "libc-headers"
        shutil.rmtree(stage, ignore_errors=True)
        self.tree("Libc/include", "", stage)
        self.tree("Libc/darwin", "os", stage)
        self.tree("Libc/libdarwin/h", "os", stage)
        self.tree("Libc/collections/PublicHeader", "os", stage)
        for folder, names in LIBC_FLAT.items():
            for name in words(names):
                self.copy(source / folder / name, stage / name)
        for name in "assumes debug_private variant_private api boot_mode_private linker_set".split():
            self.copy(source / f"os/{name}.h", stage / f"os/{name}.h")
        for path in list((stage / "sys").rglob("*.h")):
            # The kernel has the others.
            if path.name not in ("acl.h", "rbtree.h", "statvfs.h"):
                path.unlink()
        for name in ("FreeBSD", "NetBSD"):
            shutil.rmtree(stage / name)
        files = list(stage.rglob("*.h"))
        for path in files:
            # What xcodescripts/strip-header.ed takes out: parts for Libc's own build.
            text = path.read_text(errors="surrogateescape")
            if "//Begin-Libc" in text:
                text = re.sub(r"^//Begin-Libc$.*?^//End-Libc$\n", "", text, flags=re.M | re.S)
                path.write_text(text, errors="surrogateescape")
        self.unifdef(files, [*flags, "-U_USE_EXTENDED_LOCALES_"])
        for path in files:
            self.copy(path, self.include / path.relative_to(stage))
        self.copy(self.derived / "libc/x86_64/libc-features.h", self.include / "libc-features.h")

    def math(self):
        for name in ("math.h", "fenv.h"):
            for target in (name, f"architecture/i386/{name}"):
                self.copy(self.src / f"Libm/Source/Intel/{name}", self.include / target)
        self.flat("Libm/Source", ["nan.h", "complex.h"])

    def libraries(self):
        self.tree("architecture", "architecture")
        self.math()
        for name in ("libplatform", "libpthread", "libmalloc"):
            self.tree(f"{name}/include")
            self.tree(f"{name}/private")
        self.tree("libdispatch/dispatch", "dispatch")
        self.tree("libdispatch/os", "os")
        self.tree("libdispatch/private", "dispatch")
        self.copy(self.src / "Libsystem/alloc_once_private.h",
                  self.include / "os/alloc_once_private.h")
        for folder, names in PROJECTS.items():
            self.flat(folder, words(names))
        self.tree("libresolv/arpa", "arpa")
        for folder in sorted((self.src / "Libinfo").glob("*.subproj")):
            for path in folder.glob("*.h"):
                self.copy(path, self.include / path.name)
        self.flat("objc4/runtime", [f"{name}.h" for name in words(OBJC_PUBLIC)], "objc")
        self.flat("objc4/runtime", [f"{name}.h" for name in words(OBJC_PRIVATE)], "objc")

        self.flat("cctools/include/mach-o",
                  ["arch.h", "getsect.h", "ldsyms.h", "ranlib.h", "swap.h", "fat.h", "nlist.h"],
                  "mach-o")
        # The kernel's loader.h does not name every platform cctools' does.
        loader = self.include / "mach-o/loader.h"
        text = loader.read_text()
        known = set(re.findall(r"^#define\s+(\w+)", text, flags=re.M))
        theirs = (self.src / "cctools/include/mach-o/loader.h").read_text()
        missing = [
            f"#define {name} {value}\n"
            for name, value in re.findall(
                r"^#define\s+((?:PLATFORM|TOOL)_\w+)\s+(\d+)\s*$", theirs, flags=re.M)
            if name not in known
        ]
        end = text.rindex("#endif")
        loader.write_text(text[:end] + "".join(missing) + text[end:])

        self.tree("dyld/include")
        self.replace("mach-o/dyld.h", "#ifdef __DRIVERKIT_19_0",
                     "#ifndef DYLD_EXCLAVEKIT_UNAVAILABLE\n#define DYLD_EXCLAVEKIT_UNAVAILABLE\n"
                     "#endif\n\n#ifdef __DRIVERKIT_19_0")

        for name, target in {
            "pthread.h": "pthread.h", "pthread_impl.h": "pthread_impl.h",
            "pthread_spis.h": "pthread_spis.h", "sched.h": "sched.h",
            "posix_sched.h": "posix_sched.h", "pthread_spinlock.h": "spinlock_private.h",
            "pthread_workqueue.h": "workqueue_private.h",
        }.items():
            link = self.include / name
            link.unlink(missing_ok=True)
            link.symlink_to(f"pthread/{target}")

    def llvm_headers(self):
        cxx = self.include / "c++/v1"
        source = self.src / "llvm/libcxx/include"
        shutil.copytree(source, cxx, dirs_exist_ok=True)
        lines = []
        for line in (source / "__config_site.in").read_text().splitlines():
            match = re.match(r"#cmakedefine(01)?\s+(\w+)(\s+@\w+@)?\s*$", line)
            if match:
                number, name, valued = match.groups()
                value = LIBCXX.get(name)
                if number:
                    line = f"#define {name} {value or 0}"
                elif value is None:
                    line = f"/* #undef {name} */"
                else:
                    line = f"#define {name} {value}" if valued else f"#define {name}"
            elif re.match(r"@\w+@$", line.strip()):
                continue
            lines.append(line)
        (cxx / "__config_site").write_text("\n".join(lines) + "\n")
        self.copy(self.src / "llvm/libcxx/vendor/llvm/default_assertion_handler.in",
                  cxx / "__assertion_handler")
        for name in ("cxxabi.h", "__cxxabi_config.h"):
            self.copy(self.src / f"llvm/libcxxabi/include/{name}", cxx / name)
        unwind = self.src / "llvm/libunwind/include"
        for path in unwind.rglob("*.h"):
            self.copy(path, self.include / path.relative_to(unwind))

    def own(self):
        """This folder's own headers. They come before the published ones."""
        local = self.sdk / "usr/local/include"
        shutil.copytree(self.here / "include", local, dirs_exist_ok=True)
        # Apple's sources name the kernel's headers <System/...> too.
        system = local / "System"
        system.mkdir(exist_ok=True)
        for name in ("sys", "mach", "machine", "i386", "os"):
            link = system / name
            if not link.is_symlink():
                link.symlink_to(f"../../../include/{name}")
        # And one of them <Kernel/...>.
        self.copy(self.include / "sys/decmpfs.h", local / "Kernel/sys/decmpfs.h")
        self.copy(self.src / "Libc/stdlib/FreeBSD/atexit.h", system / "atexit.h")
        probes(self.src / "objc4/runtime/objc-probes.d", local / "objc-probes.h")
        probes(self.src / "libmalloc/src/magmallocProvider.d", local / "magmallocProvider.h")
        probes(self.src / "libpthread/src/plockstat.d", local / "plockstat.h")
        # Only the headers of dyld's own folder are called Fixups.h.
        (local / "Fixup.h").write_text('#include "Fixups.h"\n')

    def make(self):
        """Every step, and (step, what it says) for each one that failed. The others go on."""
        failures = []
        shutil.rmtree(self.sdk, ignore_errors=True)
        self.include.mkdir(parents=True)
        for step in (self.xnu, self.interfaces, self.libc, self.libraries, self.llvm_headers,
                     self.own):
            print(f"headers: {step.__name__}", flush=True)
            try:
                step()
            except Exception:  # noqa: BLE001: one run is to name every failure
                failures.append((step.__name__, traceback.format_exc()))
        empty = [str(path) for path in self.include.rglob("*.h") if path.stat().st_size == 0]
        if empty:
            failures.append(("own", f"error: empty headers: {empty}"))
        return failures
