# SPDX-License-Identifier: Apache-2.0
"""Reads which files an Xcode project compiles, so that no list of them is kept here.

    pbxproj.py <project.pbxproj>            the targets
    pbxproj.py <project.pbxproj> <target>   the target's sources, each with its own flags
"""

import pathlib
import re
import sys

TOKEN = re.compile(r'\s+|//[^\n]*|/\*.*?\*/|("(?:[^"\\]|\\.)*")|([{}();=,])|([^\s{}();=,"]+)', re.S)
SOURCES = {".c", ".cc", ".cpp", ".m", ".mm", ".s", ".S", ".defs", ".d"}
ESCAPES = {"n": "\n", "t": "\t"}


def tokens(text):
    position = 0
    while position < len(text):
        match = TOKEN.match(text, position)
        if not match:
            raise ValueError(f"not a project file at {position}: {text[position:position + 40]!r}")
        position = match.end()
        quoted, mark, word = match.groups()
        if quoted is not None:
            value = re.sub(r"\\(.)", lambda m: ESCAPES.get(m[1], m[1]), quoted[1:-1], flags=re.S)
            yield "word", value
        elif mark:
            yield "mark", mark
        elif word:
            yield "word", word


def parse(text):
    stream = tokens(text)

    def value(token):
        kind, what = token
        if kind == "word":
            return what
        if what == "{":
            result = {}
            while (token := next(stream)) != ("mark", "}"):
                assert next(stream) == ("mark", "=")
                result[token[1]] = value(next(stream))
                assert next(stream) == ("mark", ";")
            return result
        if what == "(":
            result = []
            while (token := next(stream)) != ("mark", ")"):
                if token != ("mark", ","):
                    result.append(value(token))
            return result
        raise ValueError(f"unexpected {what}")

    return value(next(stream))


class Project:
    def __init__(self, path):
        self.folder = pathlib.Path(path).resolve().parent.parent
        project = parse(pathlib.Path(path).read_text(encoding="utf-8"))
        self.objects = project["objects"]
        self.places = {}
        root = self.objects[project["rootObject"]]
        self._place(root["mainGroup"], root.get("projectDirPath", ""))

    def _place(self, key, folder):
        """Gives each file its path from the project's own folder."""
        item = self.objects.get(key)
        if item is None:
            return
        path = item.get("path", "")
        if item.get("sourceTree", "<group>") in ("SOURCE_ROOT", "<absolute>"):
            folder = ""
        here = "/".join(part for part in (folder, path) if part)
        self.places[key] = here
        for child in item.get("children", []):
            self._place(child, here)

    def targets(self):
        return {
            item["name"]: item
            for item in self.objects.values()
            if item["isa"].endswith("Target")
        }

    def sources(self, target):
        """The (path, flags) of each file the target compiles, in order of path."""
        result = {}
        for phase in self.targets()[target].get("buildPhases", []):
            phase = self.objects[phase]
            if phase["isa"] != "PBXSourcesBuildPhase":
                continue
            for entry in phase["files"]:
                entry = self.objects[entry]
                if entry.get("fileRef") not in self.places:
                    continue
                flags = entry.get("settings", {}).get("COMPILER_FLAGS", "")
                if isinstance(flags, list):
                    flags = " ".join(flags)
                result[self.places[entry["fileRef"]]] = flags
        for path in self._in_folders(target):
            result.setdefault(path, "")
        return sorted(result.items())

    def _in_folders(self, target):
        """The sources a target takes from folders the project follows as they are on disk. An
        exception takes a file out for a target that has the folder, and in for one that has not."""
        whole = set(self.targets()[target].get("fileSystemSynchronizedGroups", []))
        for key, group in self.objects.items():
            if group["isa"] != "PBXFileSystemSynchronizedRootGroup" or key not in self.places:
                continue
            named = set()
            for exception in group.get("exceptions", []):
                exception = self.objects[exception]
                if self.objects.get(exception.get("target"), {}).get("name") == target:
                    named |= set(exception.get("membershipExceptions", []))
            root = self.folder / self.places[key]
            if key in whole:
                files = {str(p.relative_to(root).as_posix()) for p in root.rglob("*") if p.is_file()}
                named = files - named
            for name in named:
                if pathlib.PurePosixPath(name).suffix in SOURCES:
                    yield f"{self.places[key]}/{name}"


def main():
    project = Project(sys.argv[1])
    if len(sys.argv) == 2:
        for name in project.targets():
            print(name, len(project.sources(name)))
        return
    for path, flags in project.sources(sys.argv[2]):
        print(path, flags)


if __name__ == "__main__":
    main()
