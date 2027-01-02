# SPDX-License-Identifier: Apache-2.0
"""The shell and the tools: zsh, and what Apple publishes of macOS's commands (most of it from the
BSDs). Nothing under the GPL is built or taken."""

import os
import pathlib
import re
import shutil

from builder import Unit
from libraries import OWN, PRIVATE

BISON = "bison"

# Where each tool is on a Mac, by the project it is from. The files are read from the project.
TOOLS = {
    "file_cmds": {
        "bin": "chmod cp dd df ln ls mkdir mv pax rm rmdir",
        "sbin": "mknod",
        "usr/bin": "chflags cksum compress du gzip install ipcrm mkfifo pathchk stat touch truncate xattr",
        "usr/sbin": "chown",
    },
    "shell_cmds": {
        "bin": "date echo expr hostname kill pwd realpath sleep test",
        "usr/bin": "basename dirname env false find getopt hexdump id jot killall lockf logname mktemp "
                   "nice nohup printenv printf renice script seq shlock tee time true uname users "
                   "what whereis which who xargs yes",
        "usr/sbin": "chroot",
        "usr/libexec": "path_helper",
    },
    "text_cmds": {
        "bin": "cat ed",
        "usr/bin": "banner bintrans col colrm column comm csplit cut expand fmt fold grep head join lam "
                   "look nl paste pr rev rs sed sort split tail tr ul unexpand uniq unvis vis wc",
    },
    "adv_cmds": {
        "bin": "ps stty",
        "usr/bin": "cap_mkdb gencat last locale lsvfs pkill tabs tty whois",
    },
    "ncurses": {
        "usr/bin": "clear infocmp tic toe tput tset",
    },
    "awk": {"usr/bin": "awk"},
    "patch_cmds": {"usr/bin": "cmp diff diff3 diffstat patch sdiff"},
    "less": {"usr/bin": "less"},
    "file": {"usr/bin": "file"},
    "vim": {"usr/bin": "vim xxd"},
    "bc": {"usr/bin": "bc"},
    "system_cmds": {
        "bin": "sync wait4path",
        "sbin": "dmesg nologin",
        "usr/bin": "getconf hostinfo vm_stat",
        "usr/sbin": "purge sysctl",
    },
}
# What differs from the others, as the projects' own settings have it.
DEFINES = {
    "ls": ["-DCOLORLS"],
    "sort": ['-DSORT_VERSION="199"', "-DWITHOUT_NLS", "-DSORT_THREADS"],
    "expr": ["-fwrapv"],
    "stat": ["-DHAVE_CONFIG_H=0"],
    "ps": ["-DPS_ENTITLED"],
    "grep": ["-DWITHOUT_COMPRESSION"],
    # Of the forms that it reads, those whose libraries are here: gzip's own, and compress's.
    "gzip": [*(f"-DNO_{name}_SUPPORT" for name in ("BZIP2", "LZ", "XZ")), '-DGZIP_APPLE_VERSION="file_cmds"'],
    "diffstat": ["-DHAVE_CONFIG_H"],
    "less": ['-DBINDIR="/usr/bin"', '-DSYSDIR="/etc"'],
    "file": ["-DHAVE_CONFIG_H", '-DMAGIC="/usr/share/file/magic"', "-DBUILTIN_MACHO"],
    "vim": ["-DHAVE_CONFIG_H", "-DHAVE_CLOCK_GETTIME", "-D_FORTIFY_SOURCE=0", "-DINLINE=",
            "-DSNPRINTF=vim_snprintf", "-DVSNPRINTF=vim_vsnprintf", "-DWCWIDTH_FUNCTION=utf_uint2cells",
            "-DIS_COMBINING_FUNCTION=utf_iscomposing_uint"],
    # Its own history of lines, as libedit is not here.
    "bc": ["-DBUILD_TYPE=A", "-DMAINEXEC=bc", "-DNDEBUG", "-DBC_ENABLE_HISTORY", "-DBC_ENABLE_EXTRA_MATH",
           "-DBC_ENABLED", "-DDC_ENABLED"],
    "awk": ["-D_XOPEN_SOURCE=500", "-D_DARWIN_C_SOURCE"],
    **{name: ["-DHAVE_CONFIG_H", "-D_XOPEN_SOURCE=600", "-D_DARWIN_C_SOURCE", "-D_XOPEN_SOURCE_EXTENDED"]
       for name in ("clear", "infocmp", "tic", "toe", "tput", "tset")},
}
# Folders of headers beside those of a tool's own sources.
HEADERS = {
    "gzip": ["zlib/zlib"], "file": ["file", "file/file/src", "zlib/zlib"], "less": ["less", "less/less"],
    "vim": ["vim/src", "vim/src/proto", "vim/src/libvterm/include", "vim/src/libvterm/src"],
    "bc": ["bc/bc/include"], "patch": ["patch_cmds/patch"], "diff": ["patch_cmds/diff"],
}
NEEDS = {
    "df": "util xo", "cmp": "util", "wc": "xo", "dd": "util", "du": "util", "ls": "util ncurses",
    "locale": "c++", "truncate": "util", "split": "util", "tail": "util",
    "script": "util", "last": "xo", "users": "c++", "tabs": "ncurses", "ul": "ncurses",
    "gzip": "zlib", "file": "zlib", "less": "ncurses", "vim": "ncurses",
    **{name: "ncurses" for name in ("clear", "infocmp", "tic", "toe", "tput", "tset")},
}
# Compiled with the public headers alone: a private one has a macro with the name of a word of its own (BSD).
PUBLIC = {"stty"}
# Another name of a tool, which it looks at.
NAMES = {
    "bin/[": "test", "usr/bin/egrep": "grep", "usr/bin/fgrep": "grep", "usr/bin/od": "hexdump",
    "usr/bin/readlink": "stat", "usr/bin/whoami": "id", "usr/bin/groups": "id",
    "usr/bin/chgrp": "../sbin/chown", "usr/bin/sum": "cksum", "bin/link": "ln", "bin/unlink": "rm",
    "usr/bin/base64": "bintrans", "usr/bin/uuencode": "bintrans", "usr/bin/uudecode": "bintrans",
    "usr/bin/uncompress": "compress", "usr/bin/zcat": "gzip", "usr/bin/gunzip": "gzip", "usr/bin/gzcat": "gzip",
    "usr/bin/vi": "vim", "usr/bin/view": "vim", "usr/bin/ex": "vim", "usr/bin/vimdiff": "vim",
    "usr/bin/dc": "bc", "usr/bin/zipinfo": "unzip", "usr/bin/man": "mandoc", "usr/bin/apropos": "mandoc",
    "usr/bin/whatis": "mandoc", "usr/bin/more": "less", "usr/bin/pgrep": "pkill", "usr/bin/reset": "tset",
    "usr/bin/cpio": "../../bin/pax",
    "usr/bin/tar": "../../bin/pax",
}
# Written for a program that the project makes a table for with a script of its own.
TABLES = {"getconf": "fake-gperf.awk"}
# What is no project of Xcode's: its sources, flags and libraries.
PLAIN = {
    "zip": ("zip/zip/zip30", "zip zipfile zipup fileio util globals crypt ttyio unix/unix crc32 zbz2err deflate trees",
            "-I. -DUNIX -DLARGE_FILE_SUPPORT -DUNICODE_SUPPORT -DHAVE_DIRENT_H -DHAVE_TERMIOS_H "
            "-DUIDGID_NOT_16BIT", ""),
    "unzip": ("zip/unzip/unzip60", "unzip crc32 crypt envargs explode extract fileio globals inflate list match "
              "process ttyio ubz2err unreduce unshrink zipinfo unix/unix",
              "-I. -Iunix -DUNIX -DBSD -DLARGE_FILE_SUPPORT -DUNICODE_SUPPORT", ""),
    "mandoc": ("freebsd/contrib/mandoc", """man man_macro man_validate arch att lib mdoc mdoc_argv mdoc_macro
        mdoc_markdown mdoc_state mdoc_validate st eqn roff roff_html roff_term roff_validate tbl tbl_data
        tbl_layout tbl_opts chars mandoc mandoc_aux mandoc_msg mandoc_ohash mandoc_xr msec preconv read
        compat_recallocarray eqn_html html man_html mdoc_html tbl_html mdoc_man eqn_term man_term mdoc_term term
        term_ascii term_ps term_tab term_tag tbl_term dbm dbm_map mansearch dba dba_array dba_read dba_write
        mandocdb main manpath out tag tree ../../lib/libopenbsd/ohash""",
               "-I. -I../../lib/libopenbsd -DHAVE_CONFIG_H -include reallocarray.h", "zlib"),
}
# The terminals that a host's terminal program says it is.
TERMINALS = """ansi dumb linux screen screen-256color tmux tmux-256color vt100 vt220 xterm
    xterm-256color""".split()
# zsh's functions for its own commands. Two files of others' are under the GPL, and any that says so
# is left out.
GPL = re.compile(r"GNU General Public|\bGPL", re.I)


class Programs:
    def __init__(self, builder, pins):
        self.b = builder
        self.pins = pins
        self.src = builder.src
        self.root = builder.root
        self.made = builder.obj / "made"
        self.system = str(builder.root / "usr/lib/libSystem.B.dylib")
        self.tree = f"-Wl,-syslibroot,{builder.root}"
        self.libraries = {"c++": [str(builder.root / f"usr/lib/lib{name}.dylib") for name in ("c++.1", "c++abi")]}

    def project(self, name, target):
        from pbxproj import Project
        project = Project(self.src / name / f"{name}.xcodeproj/project.pbxproj")
        for path, flags in project.sources(target):
            yield project.folder / path, flags.split()

    def compiler(self):
        """A compiler and linker for a configure script, which knows nothing of this folder's ways."""
        path = self.made / "dsg-cc"
        flags = " ".join(self.b.target())
        path.write_text(f"""#!/usr/bin/env bash
link=1
for word in "$@"; do
    case "$word" in -c | -E | -S | -M | -MM) link= ;; esac
done
command=({self.b.ccache or ''} {self.b.tool('clang')} {flags} -w)
if [[ -n "$link" ]]; then
    exec "${{command[@]}}" -fuse-ld=lld -nostdlib -Wl,-w -Wl,-adhoc_codesign -Wl,-fixup_chains {self.tree} \\
        "$@" ${{DSG_LINKS_ALSO:-}} {self.system}
fi
exec "${{command[@]}}" -ffile-prefix-map={self.b.work}= "$@"
""")
        path.chmod(0o755)
        return path

    def configured(self, library, folder, options, variables, goals, settles=None):
        """Configures and makes a project in a copy of its own, in which `settles` may change what was
        configured. Whether that went well."""
        into = self.b.obj / library
        shutil.rmtree(into, ignore_errors=True)
        shutil.copytree(folder, into, symlinks=True)
        environment = {
            "CC": str(self.compiler()), "CPP": f"{self.compiler()} -E", "CFLAGS": "-Os",
            "AR": self.b.tool("llvm-ar"), "RANLIB": self.b.tool("llvm-ranlib"),
            "NM": self.b.tool("llvm-nm"), "STRIP": self.b.tool("llvm-strip"), **variables,
        }
        if not self.b.run(library, "configure", ["sh", "configure", "--build=x86_64-pc-linux-gnu",
                                                 "--host=x86_64-apple-darwin25", *options],
                          cwd=into, env=environment):
            # Why a question of its was answered as it was.
            log = into / "config.log"
            self.b.log(library, log.read_text(errors="replace") if log.exists() else "")
            return None
        if settles:
            settles(into)
        for goal in goals:
            if not self.b.run(library, f"make {' '.join(goal)}", ["make", f"-j{self.b.jobs}", *goal],
                              cwd=into, env=environment):
                return None
        return into

    def ncurses(self):
        """As its Xcode project has it: the scripts that make part of its sources, and the library with the
        functions of both versions that programs for macOS may be linked with."""
        root = self.src / "ncurses"
        made = self.made / "ncurses"
        shutil.rmtree(made, ignore_errors=True)
        made.mkdir()
        # Two programs of its build run on this computer, which the project's own way for other systems makes.
        # The headers say there since when macOS has each function.
        unsaid = self.made / "no_availability.h"
        unsaid.write_text("".join(f"#define __{name}_AVAILABLE(...)\n" for name in ("OSX", "IOS", "TVOS", "WATCHOS")))
        host = self.configured("ncurses", root / "ncurses", [
            "--enable-widec", "--without-ada", "--without-cxx", "--without-cxx-binding", "--without-progs",
            "--without-tests", "--with-build-cc=cc", f"--with-build-cppflags=-include {unsaid}",
        ], {"BUILD_CC": "cc"}, [["-C", "include"], ["-C", "ncurses", "make_hash", "make_keys"]])
        if host is None:
            return
        for name in ("make_hash", "make_keys"):
            shutil.copy2(host / "ncurses" / name, made / name)
        # What the scripts ask for Xcode's compiler with.
        asks = self.made / "xcode"
        asks.mkdir(exist_ok=True)
        (asks / "xcrun").write_text(f"#!/bin/sh\necho {self.compiler()}\n")
        (asks / "xcrun").chmod(0o755)
        environment = {"PROJECT_DIR": str(root), "BUILT_PRODUCTS_DIR": str(made), "PLATFORM_NAME": "macosx",
                       "PATH": f"{asks}:{os.environ['PATH']}"}
        for script in ("bootstrap_headers", "bootstrap_sources", "derived_headers", "derived_sources"):
            if not self.b.run("ncurses", script, ["sh", root / f"xcodescripts/{script}.sh"], cwd=made,
                              env=environment):
                return
        self.headers = self.made / "ncurses-headers"
        shutil.rmtree(self.headers, ignore_errors=True)
        self.headers.mkdir()
        for path in (made / "curses.h", made / "term.h", *(root / f"ncurses/include/{name}.h" for name in (
                "ncurses_dll", "unctrl", "nc_tparm", "termcap", "tic", "term_entry"))):
            shutil.copyfile(path, self.headers / path.name)
        (self.headers / "ncurses.h").symlink_to("curses.h")
        # The project names what the scripts made by the name alone.
        units = [Unit(path if path.exists() else made / path.name, flags)
                 for path, flags in self.project("ncurses", "libncurses") if path.suffix == ".c"]
        objects = self.b.compile("ncurses", units, [
            "-Os", "-std=gnu99", "-DHAVE_CONFIG_H", "-D_XOPEN_SOURCE=600", "-DSIGWINCH=28", "-DNDEBUG",
            "-D_XOPEN_SOURCE_EXTENDED", "-DNCURSES_OPAQUE=0", "-DNCURSES_WANT_BASEABI", "-D_NCURSES_LIBBUILD",
            "-I", str(made), "-I", str(root / "ncurses/include"), "-I", str(root / "ncurses/ncurses"),
            "-I", str(root / "ncurses/progs")])
        install = "/usr/lib/libncurses.5.4.dylib"
        self.b.dylib("ncurses", objects, self.root, install, [
            self.tree, "-Wl,-undefined,error", self.system], "5.4", "5.4")
        for name in ("libncurses.dylib", "libcurses.dylib", "libtermcap.dylib"):
            self.link_to(f"usr/lib/{name}", "libncurses.5.4.dylib")
        self.libraries["ncurses"] = [str(self.root / install[1:])]

        # The build computer's tic writes the same format, in folders named by a letter. macOS names
        # them by the letter's number, as its file system does not tell a from A.
        letters = self.made / "terminfo"
        shutil.rmtree(letters, ignore_errors=True)
        letters.mkdir()
        self.b.run("ncurses", "the descriptions of terminals", [
            "tic", "-x", "-e", ",".join(TERMINALS), "-o", letters,
            self.src / "ncurses/ncurses/misc/terminfo.src"])
        for path in letters.glob("?/*"):
            target = self.root / f"usr/share/terminfo/{ord(path.parent.name):02x}/{path.name}"
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)

    def small(self):
        """What tools have in themselves of libraries that are not whole here."""
        util = [Unit(self.src / "libutil" / f"{name}.c", [])
                for name in ("expand_number", "humanize_number", "getmntopts")]
        objects = self.b.compile("util", util, ["-Os", "-std=gnu17", *PRIVATE])
        self.libraries["util"] = [str(self.b.archive("util", objects, self.b.obj / "libutil.a"))]
        root = self.src / "libxo"
        # Its sources name the header as the one of a folder, and so does wc.
        xo = [Unit(root / "libxo" / f"{name}.c", []) for name in (
            "libxo", "xo_encoder", "xo_format", "xo_syslog", "xo_tolower", "xo_toupper", "xo_utf8")]
        objects = self.b.compile("xo", xo, [
            "-Os", "-std=gnu17", "-I", str(self.b.here / "lib"), "-I", str(root), "-I", str(root / "libxo"),
            '-DXO_ENCODERDIR=""', '-DXO_FILTERDIR=""', '-DXO_SHAREDIR=""'])
        self.libraries["xo"] = [str(self.b.archive("xo", objects, self.b.obj / "libxo.a"))]
        zlib = [Unit(path, flags) for path, flags in self.project("zlib", "libz_static")
                if path.suffix == ".c"]
        objects = self.b.compile("zlib", zlib, ["-Os", "-DUSE_MMAP", "-DHAVE_UNISTD_H",
                                                "-I", str(self.src / "zlib/zlib"), *OWN])
        self.libraries["zlib"] = [str(self.b.archive("zlib", objects, self.b.obj / "libz.a"))]

    def link_to(self, name, target):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
        path.symlink_to(target)

    def tool(self, project, name, where):
        folders, units = set(), []
        sources = list(self.project(project, name))
        if name == "vim":
            # Its terminal is a library of its own in the project. What asks the host for its clipboard and for
            # the encodings of macOS needs parts that are not published, and is left out.
            sources = [one for one in (*sources, *self.project(project, "libvterm"))
                       if one[0].name not in ("os_macosx.m", "os_mac_conv.c")]
            config = self.src / "vim/src/auto/config.h"
            config.write_text(re.sub(r"^#define HAVE_ICONV.*$", "", config.read_text(), flags=re.M))
        for path, flags in sources:
            if name in TABLES and not path.exists() and path.with_suffix(".gperf").exists():
                table = self.made / f"{name}-{path.name}"
                made = 'awk -f "$1" "$2" > "$3"'
                if not self.b.run(name, f"the table of {path.name}", [
                        "sh", "-c", made, "sh", path.with_name(TABLES[name]), path.with_suffix(".gperf"), table]):
                    return
                folders.add(path.parent)
                path = table
            elif name == "bc" and not path.exists():
                # A text that it has in itself, as bc's own script makes a source of it.
                made, script = self.made / f"bc-{path.name}", self.src / "bc/bc/gen/strgen.sh"
                text = {"lib.c": "lib.bc 0 bc_lib bc_lib_name 1 1", "lib2.c": "lib2.bc 0 bc_lib2 bc_lib2_name 1 1",
                        "bc_help.c": "bc_help.txt 0 bc_help", "dc_help.c": "dc_help.txt 0 dc_help"}[path.name].split()
                if not self.b.run(name, f"the text {path.name}", [
                        "sh", script, script.with_name(text[0]), made, *text[1:]], cwd=script.parent.parent):
                    return
                path = made
            elif path.suffix == ".y":
                # bison's, as yacc's, puts the parser where it is told.
                parser = self.made / f"{name}-{path.stem}.c"
                if not self.b.run(name, f"the parser of {path.name}", [BISON, "-y", "-o", parser, path]):
                    return
                folders.add(path.parent)
                path = parser
            elif path.suffix not in (".c", ".cc", ".m"):
                continue
            folders.add(path.parent)
            units.append(Unit(path, flags))
        if not units:
            self.b.fail(name, project, f"error: {project} has no sources of {name}")
            return
        includes = [flag for folder in sorted(folders) for flag in ("-I", str(folder))]
        includes += [flag for folder in HEADERS.get(name, ()) for flag in ("-I", str(self.src / folder))]
        if name == "file":
            # As Apple configured it, without the two libraries that are not here.
            own = self.made / "file"
            own.mkdir(exist_ok=True)
            lines = (self.src / "file/config.h").read_text().splitlines(keepends=True)
            (own / "config.h").write_text("".join(
                line for line in lines if not re.search(r"^#define \w*(BZ|LZMA|XZ)", line)))
            includes = ["-I", str(own), *includes]
        if project == "ncurses":
            # It is the project whose own headers these are.
            includes += [flag for folder in (self.made / "ncurses", *(self.src / "ncurses/ncurses" / part for part in (
                "include", "ncurses", "progs"))) for flag in ("-I", str(folder))]
        if name in NEEDS:
            includes += ["-I", str(self.src / "libxo")]
        if "ncurses" in NEEDS.get(name, ""):
            if "ncurses" not in self.libraries:
                return
            includes += ["-I", str(self.headers)]
        for unit in units:
            unit.flags += ["-std=gnu++20"] if unit.source.suffix == ".cc" else ["-std=gnu17"]
        objects = self.b.compile(f"tool-{name}", units, [
            "-Os", "-fno-common", "-D__FBSDID=__RCSID", "-D_DARWIN_USE_64_BIT_INODE",
            *DEFINES.get(name, []), *includes, *(OWN if name in PUBLIC else PRIVATE)])
        libraries = [part for need in NEEDS.get(name, "").split() for part in self.libraries.get(need, [])]
        if self.b.link(f"tool-{name}", objects, self.root / where / name, [
                self.tree, "-Wl,-dead_strip", "-Wl,-undefined,error", *libraries, self.system]):
            for folder in sorted(folders):
                self.pages(folder, name)

    def pages(self, folder, name):
        """The pages of the manual that a program's source has of it."""
        for page in folder.glob(f"{name}.[1-8]"):
            target = self.root / f"usr/share/man/man{page.suffix[1:]}" / page.name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(page, target)

    def plain(self, name):
        folder, sources, flags, needs = PLAIN[name]
        folder = self.src / folder
        flags = [f"-I{folder / word[2:]}" if word.startswith("-I") else word for word in flags.split()]
        objects = self.b.compile(f"tool-{name}", [Unit(folder / f"{source}.c", []) for source in sources.split()], [
            "-Os", "-std=gnu89" if name != "mandoc" else "-std=gnu17", "-D_DARWIN_C_SOURCE",
            "-Wno-error=implicit-function-declaration", "-Wno-error=implicit-int", "-Wno-error=int-conversion",
            *flags, *(part for need in needs.split() for part in ("-I", str(self.src / f"{need}/{need}"))), *OWN])
        libraries = [part for need in needs.split() for part in self.libraries.get(need, [])]
        if self.b.link(f"tool-{name}", objects, self.root / "usr/bin" / name, [
                self.tree, "-Wl,-dead_strip", "-Wl,-undefined,error", *libraries, self.system]):
            for pages in (folder, folder / "man"):
                self.pages(pages, name)

    def tools(self):
        for project, places in TOOLS.items():
            for where, names in places.items():
                for name in names.split():
                    self.tool(project, name, where)
        for name in PLAIN:
            self.plain(name)
        for name, target in NAMES.items():
            self.link_to(name, target)
            page = self.root / f"usr/share/man/man1/{pathlib.PurePath(target).name}.1"
            if page.exists() and pathlib.PurePath(name).name not in ("man", "["):
                self.link_to(f"usr/share/man/man1/{pathlib.PurePath(name).name}.1", page.name)
        self.vim_files()
        # What file knows files by, as its sources have it: it reads the text where nothing was made of it.
        magic = self.src / "file/file/magic"
        texts = [magic / "Header", magic / "Localstuff", *sorted((magic / "Magdir").iterdir())]
        target = self.root / "usr/share/file/magic"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(b"".join(path.read_bytes() for path in texts if path.is_file()))

    @staticmethod
    def zsh_modules(folder):
        """Has the modules that macOS's zsh loads from files be in the shell, which its INSTALL leaves to
        this file for a shell without loading. Those that need something else stay out (zsh/pcre), and so
        does the one that asks a new user questions."""
        listed = folder / "config.modules"
        lines = listed.read_text().splitlines()
        for number, line in enumerate(lines):
            words = dict(word.split("=", 1) for word in line.split(" ")[:5] if "=" in word)
            if line.startswith("#") or words.get("link") != "no" or words["name"] in (
                    "zsh/newuser", "zsh/example"):
                continue
            own = (folder / words["modfile"]).read_text().splitlines()
            if "link=dynamic" in own:
                load = "yes" if "load=yes" in own else "no"
                lines[number] = line.replace(" link=no ", " link=static ", 1).replace(
                    " load=no", f" load={load}", 1)
        listed.write_text("\n".join(lines) + "\n")

    def vim_files(self):
        """What vim reads as it runs: how each kind of file is shown and edited. Its manual, its lessons, its
        words for spelling and its messages in other languages are some 20 MiB more, and are left out, as is
        every file that says it is under the GPL."""
        source, target = self.src / "vim/runtime", self.root / "usr/share/vim/vim91"
        shutil.rmtree(target, ignore_errors=True)
        for path in sorted(source.rglob("*.vim")):
            part = path.relative_to(source)
            if part.parts[0] in ("doc", "spell", "tutor", "lang", "pack", "keymap", "print", "tools", "macros"):
                continue
            if "testdir" in part.parts or GPL.search(path.read_text(errors="replace")):
                continue
            (target / part).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target / part)

    def zsh(self):
        if "ncurses" not in self.libraries:
            self.b.fail("zsh", "ncurses", "error: there is no ncurses to build it with")
            return
        source = self.src / "zsh"
        cache = self.made / "zsh.cache"
        # What a script that cannot run a program of the guest's would get wrong, as Apple answers it.
        shutil.copyfile(source / "configure.cache-embedded", cache)
        staged = self.b.obj / "zsh-installed"
        shutil.rmtree(staged, ignore_errors=True)
        folder = self.configured("zsh", source / "zsh", [
            "--prefix=/usr", "--bindir=/bin", "--mandir=/usr/share/man", "--with-tcsetpgrp",
            "--enable-multibyte", "--enable-unicode9", "--enable-max-function-depth=700",
            "--disable-dynamic", "--disable-gdbm", "--with-term-lib=ncurses", f"--cache-file={cache}",
        ], {
            "CPPFLAGS": f"-DUSE_GETCWD -I{self.headers}",
            "LDFLAGS": f"-L{self.root}/usr/lib",
        }, [[], ["install.bin", "install.fns", f"DESTDIR={staged}"]], self.zsh_modules)
        if folder is None:
            return
        (self.root / "bin").mkdir(exist_ok=True)
        shutil.copyfile(staged / "bin/zsh", self.root / "bin/zsh")
        (self.root / "bin/zsh").chmod(0o755)
        # It is a POSIX shell under this name.
        self.link_to("bin/sh", "zsh")
        functions = staged / "usr/share/zsh"
        left = []
        for path in list(functions.rglob("*")):
            if path.is_file() and GPL.search(path.read_text(errors="replace")):
                left.append(path.name)
                path.unlink()
        self.b.log("zsh", f"left out for their licence: {' '.join(sorted(left))}\n")
        shutil.copytree(functions, self.root / "usr/share/zsh", symlinks=True, dirs_exist_ok=True)
        etc = self.root / "private/etc"
        etc.mkdir(parents=True, exist_ok=True)
        for name in ("zprofile", "zshrc"):
            shutil.copyfile(source / name, etc / name)

    def sudo(self):
        """Its policy is inside it, and it knows the passwords that the first user is made with."""
        password = self.b.compile("sudo", [Unit(self.b.here / "init/password.c", ["-std=gnu17"])],
                                  ["-Os", *PRIVATE])
        library = self.b.archive("sudo", password, self.b.obj / "libdsgpassword.a")
        folder = self.configured("sudo", self.src / "sudo", [
            "--prefix=/usr", "--sysconfdir=/etc", "--with-rundir=/var/run/sudo", "--with-vardir=/var/db/sudo",
            "--without-pam", "--with-passwd", "--without-logincap", "--without-noexec", "--without-sendmail",
            "--with-logging=syslog", "--with-editor=/bin/ed", "--with-env-editor", "--disable-shared",
            "--enable-static-sudoers", "--disable-intercept", "--disable-openssl", "--disable-gcrypt",
            "--disable-zlib", "--disable-nls", "--disable-log-server", "--disable-log-client",
            "--disable-hardening", "--disable-year2038",
        ], {
            "CPPFLAGS": "-Dcrypt=dsg_crypt",
            # Not as a library of configure's, which would give it to the compiler of this computer too.
            "DSG_LINKS_ALSO": str(library),
            # openpty() is in util.h, and this is another library's.
            "ac_cv_header_libutil_h": "no",
            # A program of this system finds each name in the library that it says.
            "ax_cv_check_ldflags___Wl__force_flat_namespace": "no",
            "ax_cv_check_ldflags___Wl__flat_namespace": "no",
        }, [["-C", part] for part in (
            "lib/util", "lib/protobuf-c", "lib/eventlog", "lib/iolog", "plugins/sudoers", "src")])
        if folder is None:
            return
        for made, where in (("src/sudo", "usr/bin/sudo"), ("plugins/sudoers/visudo", "usr/sbin/visudo")):
            (self.root / where).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(folder / made, self.root / where)
            (self.root / where).chmod(0o755)

    def manual(self):
        """The index by which man(1) finds a page, and apropos(1) and whatis(1) what pages say. The same program writes
        it here, built for this computer, as the guest's system cannot be written to."""
        pages = self.root / "usr/share/man"
        # These have theirs elsewhere than beside their sources.
        for where, name in (("zsh/zsh/Doc", "zsh*"), ("vim/runtime/doc", "vim"), ("vim/runtime/doc", "xxd")):
            self.pages(self.src / where, name)
        folder = self.b.obj / "host-mandoc"
        shutil.copytree(self.src / PLAIN["mandoc"][0], folder)
        zlib = folder / "zlib"
        shutil.copytree(self.src / "zlib/zlib", zlib)
        (folder / "config.h").unlink(missing_ok=True)
        (folder / "configure.local").write_text(
            f'CC=cc\nCFLAGS="-O1 -w -I{zlib}"\nLDFLAGS="-L{zlib}"\nBUILD_CGI=0\n')
        files = [str(file) for file in sorted(zlib.glob("*.c"))]
        for what, command in {
            "zlib": ["cc", "-O1", "-w", "-DHAVE_UNISTD_H", "-include", "stdint.h", "-c", *files],
            "an archive": ["sh", "-c", "ar rcs libz.a *.o"],
        }.items():
            if not self.b.run("manual", what, command, cwd=zlib):
                return
        for command in (["./configure"], ["make", "mandoc"], ["ln", "-sf", "mandoc", "makewhatis"],
                        ["./makewhatis", pages]):
            if not self.b.run("manual", pathlib.PurePath(command[0]).name, command, cwd=folder):
                return
        if not (pages / "mandoc.db").exists():
            raise RuntimeError("error: the manual has no index")

    def make(self):
        for step in (self.ncurses, self.small, self.tools, self.zsh, self.sudo, self.manual):
            print(f"programs: {step.__name__}", flush=True)
            try:
                step()
            except Exception as error:  # noqa: BLE001: the others are still built
                self.b.log("programs", f"### {step.__name__}\n{error!r}\n")
                self.b.fail("programs", step.__name__, f"error: {error!r}")

    def files(self):
        """Every program of the root, for the checks."""
        for folder in ("bin", "sbin", "usr/bin", "usr/sbin", "usr/libexec"):
            for path in sorted((self.root / folder).glob("*")):
                if path.is_file() and not path.is_symlink():
                    yield str(path.relative_to(self.root))
