"""The list of the works a package is made of, which the licence screen of the settings shows.

Each product has a generator of its own, which knows what its packages hold and writes the licence
files that go into them. It gives the same works to this module, which writes two more files beside
those:

    licences.json       every work: its name, whose it is, its licence, what it does, where it is from
    licence-texts.gz    the texts of their licences and notices, unchanged

The texts are one gzip member after another, and the list has the place of each. So the screen reads the
list alone and takes out a text when somebody opens it, and `zcat licence-texts.gz` prints them all.

A work is a dictionary:

    id          what tells it from the others of the list
    name        as its makers call it
    licence     an SPDX expression
    texts       [(title, text)], its own licence and notices
    version     may be left out, as everything below
    holders     whose it is, as its own licence or notice says; what `holders_of` finds in the texts when
                this is left out, and None when nobody is named
    purpose     a key of purposes.json: what it does in the product, in each language
    about       what it is in its makers' own words, where nobody wrote a purpose
    group       "foundation" (the large works the product stands on), "part" or "library"
    of          the id of the work it is a part of
    page        the project's page
    source      where the source that the product is built from is
    people      where the project names everybody who made it
    changes     where the changes of this project to the work are; left out when it is unchanged
    offer       for a copyleft licence: where its whole source is, and how to put a changed one in
    more        another list that has what is inside it, which the app knows the place of
"""

import gzip
import json
import re
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path

HERE = Path(__file__).resolve().parent
FORMAT = 1
LIST = "licences.json"
TEXTS = "licence-texts.gz"
GROUPS = ("foundation", "part", "library")
# The languages of every settings app.
LANGUAGES = ("en", "ko", "ja", "zh-CN", "zh-TW", "es", "fr", "de", "pt-BR", "ru", "it", "vi", "id", "tr")
FIELDS = {"id", "name", "licence", "texts", "version", "holders", "purpose", "about", "group", "of", "page",
          "source", "people", "changes", "offer", "more"}
# What the licences call themselves, by the name that SPDX gives them.
NAMES = {
    "0BSD": "BSD Zero Clause License",
    "APSL-2.0": "Apple Public Source License 2.0",
    "Apache-2.0": "Apache License 2.0",
    "BSD-1-Clause": "BSD 1-Clause License",
    "BSD-2-Clause": "BSD 2-Clause License",
    "BSD-3-Clause": "BSD 3-Clause License",
    "BSL-1.0": "Boost Software License 1.0",
    "Beerware": "Beerware License",
    "CC-BY-3.0": "Creative Commons Attribution 3.0",
    "CC-BY-4.0": "Creative Commons Attribution 4.0",
    "CC0-1.0": "Creative Commons Zero 1.0",
    "FTL": "FreeType License",
    "GCC-exception-3.1": "GCC Runtime Library Exception 3.1",
    "GPL-2.0-only": "GNU General Public License 2",
    "GPL-3.0-only": "GNU General Public License 3",
    "GPL-3.0-or-later": "GNU General Public License 3 or later",
    "HPND": "Historical Permission Notice and Disclaimer",
    "ISC": "ISC License",
    "LGPL-2.1-or-later": "GNU Lesser General Public License 2.1 or later",
    "LLVM-exception": "LLVM Exception",
    "LicenseRef-KOGL-Type-1": "Korea Open Government License Type 1",
    "LicenseRef-Public-Domain": "Public domain",
    "LicenseRef-WinFsp-FLOSS-exception": "WinFsp FLOSS exception",
    "Linux-syscall-note": "Linux Syscall Note",
    "MIT": "MIT License",
    "MPL-2.0": "Mozilla Public License 2.0",
    "MS-RL": "Microsoft Reciprocal License",
    "NCSA": "University of Illinois/NCSA Open Source License",
    "OFL-1.1": "SIL Open Font License 1.1",
    "Unicode-3.0": "Unicode License v3",
    "Unicode-DFS-2016": "Unicode License Agreement (2016)",
    "Unlicense": "The Unlicense",
    "X11": "X11 License",
    "Zlib": "zlib License",
    "bzip2-1.0.6": "bzip2 License",
    "libpng-2.0": "PNG Reference Library License 2",
}
# The files of a crate or a package that have its licence or its notices.
FILES = ("licen", "copying", "notice", "unlicense", "copyright")
# Licences that let a work be linked into a program under the Apache License 2.0. The GPL, the LGPL
# and the AGPL do not.
ALLOWED = {
    "0BSD", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-1-Clause", "BSD-2-Clause",
    "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "ISC", "MIT", "Unicode-3.0", "Unicode-DFS-2016",
    "Unlicense", "Zlib",
}


class Wrong(Exception):
    """What keeps a package from being made, for its maker to read."""


# --- Whose a work is.

MARKS = re.compile(r"^(?:\s|[*#;/|>]|//|--(?!\S)|\.\.)+|(?:\s|\*/)+$")
SAYS = re.compile(
    r"^(?:(?:all |some )?portions?(?: of [^.]{1,60}?)?(?: are| is)?,?\s+)?"
    r"(?:copyright\b|copr\.|©|\(c\)(?=\s*(?:\d{4}|[A-Z])))"
    r"|^copyrights in the \S+ project\b"
    r"|^\S+ (?:is|-) copyright\b"
    r"|\bare copyright \(c\)"
    r"|^the \S+ project is copyright\b", re.I)
# The words that follow "copyright" where a licence talks about it in place of naming somebody.
TALKS = re.compile(
    r"^(?:\(c\)|©)?\s*copyright(?:ed)?\s*(?:notices?|holders?|owners?|licen[cs]es?|statements?|and|or|laws?|interest|"
    r"assignment|in|is|to|on|of|ownership|protection|status|disclaimer|date|information|years?)\b"
    r"|^copyright--"
    r"|^\(c\)\s+(?:You|The|This|If|In|Each|Any|for|or|a)\b", re.I)
BLANK = re.compile(r"yyyy|name of (?:copyright )?(?:owner|author)|<year>|<copyright holders?>|\[year\]|\[fullname\]|<makers>", re.I)
# The Free Software Foundation holds the text of its licences, not what is under them.
OF_THE_TEXT = re.compile(r"Free Software Foundation", re.I)


def holders_of(texts: list) -> list:
    """The lines of the texts that say whose the work is, as they stand there. A line that only the next
    one finishes has that one's words as well."""
    found = []
    for text in texts:
        gnu = re.search(r"GNU (?:LESSER |LIBRARY )?GENERAL PUBLIC LICENSE", text) is not None
        lines = [MARKS.sub("", line) for line in text.splitlines()]
        for at, line in enumerate(lines):
            if not SAYS.search(line) or TALKS.search(line) or BLANK.search(line) or len(line) > 300:
                continue
            following = lines[at + 1] if at + 1 < len(lines) else ""
            unfinished = line.endswith(",") or re.search(r"(?:©|\(c\)|copyright)[\s\d,\-–]*(?:by)?$", line, re.I)
            if unfinished and following and not SAYS.search(following) and len(following) < 120:
                line = f"{line} {following}"
            if re.fullmatch(r"(?:copyright|©|\(c\)|by\b|[\s\d,.:\-–])*", line, re.I) or (gnu and OF_THE_TEXT.search(line)):
                continue
            line = re.sub(r"\s+", " ", line)
            # In a sentence on what it is the copyright of, as bzip2 has it.
            within = re.search(r"\bare (copyright \(c\)[^.]*\.)", line, re.I)
            line = within[1] if within else line
            if line not in found:
                found.append(line)
    return found


# --- The crates of Cargo.

def metadata(workspace: Path, target: str) -> dict:
    told = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target,
         "--manifest-path", str(workspace / "Cargo.toml")],
        check=True, stdout=subprocess.PIPE, encoding="utf-8")
    return json.loads(told.stdout)


def crates_of(told: dict, programs: list) -> list:
    """The crates from outside this repository that are built into the packages `programs`."""
    packages = {package["id"]: package for package in told["packages"]}
    names = {package["name"]: package["id"] for package in told["packages"] if package["source"] is None}
    missing = [name for name in programs if name not in names]
    if missing:
        raise Wrong(f"the workspace has no package {', '.join(missing)}")
    needs = {node["id"]: node["deps"] for node in told["resolve"]["nodes"]}
    seen, left = set(), [names[name] for name in programs]
    while left:
        one = left.pop()
        if one in seen:
            continue
        seen.add(one)
        left += [need["pkg"] for need in needs[one]
                 if any(kind["kind"] is None for kind in need["dep_kinds"])]
    return [packages[one] for one in seen if packages[one]["source"] is not None]


def fits(expression: str, licences: set) -> bool:
    """Whether a crate under the SPDX expression can be taken under `licences` alone."""
    # Some crates still write "MIT/Apache-2.0".
    words = re.split(r"(\(|\)|\bAND\b|\bOR\b)", expression.replace("/", " OR "))
    words = [word.strip() for word in words if word.strip()]
    unread = Wrong(f"the licence \"{expression}\" cannot be read")

    def either(at: int) -> tuple:
        good, at = both(at)
        while at < len(words) and words[at] == "OR":
            other, at = both(at + 1)
            good = good or other
        return good, at

    def both(at: int) -> tuple:
        good, at = one(at)
        while at < len(words) and words[at] == "AND":
            other, at = one(at + 1)
            good = good and other
        return good, at

    def one(at: int) -> tuple:
        if at >= len(words) or words[at] in (")", "AND", "OR"):
            raise unread
        if words[at] != "(":
            return words[at] in licences, at + 1
        good, at = either(at + 1)
        if at >= len(words) or words[at] != ")":
            raise unread
        return good, at + 1

    good, end = either(0)
    if end != len(words):
        raise unread
    return good


def read(file: Path) -> str:
    return file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()


def texts_of(crate: dict) -> list:
    """The texts a crate comes with, each with the name of its file, also those of what it took from
    others, in its folders."""
    folder = Path(crate["manifest_path"]).parent
    return [(file.relative_to(folder).as_posix(), read(file)) for file in sorted(folder.rglob("*"))
            if file.is_file() and file.name.lower().startswith(FILES) and file.suffix != ".rs"]


def crate_works(crates: list, standard: dict) -> list:
    """The crates as works. `standard` has the text of a licence by its SPDX name, for a crate that
    comes without one. That of the MIT licence has a place for its makers' names, which the licence asks
    for whether the maker left the text out or not."""
    works, wrong = [], []
    for crate in sorted(crates, key=lambda crate: (crate["name"], crate["version"])):
        name = f"{crate['name']} {crate['version']}"
        licence = crate["license"]
        if not licence or not fits(licence, ALLOWED):
            wrong.append(f"{name} is under \"{licence or 'no licence it names'}\", which is not in ALLOWED")
            continue
        texts = texts_of(crate)
        authors = [author for author in crate["authors"] if author.strip()]
        if not texts:
            own = next((text for text in standard if fits(licence, {text})), None)
            if own is None:
                wrong.append(f"{name}, under \"{licence}\", comes without the text of its licence")
                continue
            makers = ", ".join(authors) or f"the authors of {crate['name']}"
            texts = [(NAMES[own], standard[own].replace("<makers>", makers))]
            holders = authors
        else:
            # Where its licence names nobody, its package may.
            holders = holders_of([text for _, text in texts]) or authors
        about = " ".join((crate["description"] or "").split())
        works.append({
            "id": f"crate:{crate['name']}@{crate['version']}", "name": crate["name"], "version": crate["version"],
            "licence": re.sub(r"\s*/\s*", " OR ", licence), "texts": texts, "holders": holders or None,
            "about": about, "group": "library",
            "page": https(crate["repository"]) or https(crate.get("homepage")),
            "source": f"https://crates.io/crates/{crate['name']}/{crate['version']}",
        })
    if wrong:
        raise Wrong("\n".join(wrong))
    return works


def https(address) -> str:
    """The address as the screen may open it, or nothing."""
    address = (address or "").strip().replace("http://", "https://", 1)
    return address if re.fullmatch(r"https://[^\s\"<>]+", address) else ""


# --- The standard library of Rust, in every one of the programs.

def rust_notices() -> Path:
    """What Rust comes with for whoever hands on a program with its standard library in it."""
    root = subprocess.run(["rustc", "--print", "sysroot"], check=True, stdout=subprocess.PIPE,
                          encoding="utf-8").stdout.strip()
    file = Path(root) / "share/doc/rust/COPYRIGHT-library.html"
    if not file.is_file():
        raise Wrong(f"this Rust has no {file}, the notices of its standard library")
    return file


def rust_licences(notices: Path) -> list:
    """The licences that Rust's own files are under, from beside that page."""
    return [(name, read(notices.parent / "licenses" / name)) for name in
            ("Apache-2.0.txt", "MIT.txt", "LLVM-exception.txt", "Unicode-3.0.txt", "BSD-2-Clause.txt")]


class _Notices(HTMLParser):
    """Reads that page: what it says of Rust's own files, and the packages with their texts."""

    def __init__(self):
        super().__init__()
        self.own, self.packages = [], []
        self._into, self._tags = None, []
        self._title = self._text = None

    def handle_starttag(self, tag, attributes):
        if tag in ("style", "script", "title"):
            self._tags.append(tag)
        elif tag == "h3":
            self._title = ""
        elif tag == "summary":
            self._text = ["", ""]
        elif tag in ("p", "li", "h1", "h2", "pre", "br", "div", "details") and self._text is None:
            (self.packages[-1]["said"] if self.packages else self.own).append("\n")

    def handle_endtag(self, tag):
        if self._tags and tag == self._tags[-1]:
            self._tags.pop()
        elif tag == "h3":
            title = self._title.replace("📦", "").strip()
            self._title = None
            at = re.fullmatch(r"(.+?)-(\d+\.\d+\.\d+\S*)", title)
            self.packages.append({"name": at[1] if at else title, "version": at[2] if at else "", "said": [], "texts": []})
        elif tag == "summary":
            self._into = "text"
        elif tag == "details" and self._text is not None:
            title, text = (part.strip() for part in self._text)
            (self.packages[-1]["texts"] if self.packages else self.own).append((title, text))
            self._text = self._into = None

    def handle_data(self, data):
        if self._tags:
            return
        if self._title is not None:
            self._title += data
        elif self._text is not None:
            self._text[1 if self._into else 0] += data
        elif self.packages:
            self.packages[-1]["said"].append(data)
        else:
            self.own.append(data)


def rust_works(page: str, licences: list, purpose: str) -> list:
    """Rust's standard library as a work, and what it is made of as parts of it. `licences` are the texts
    of those the page only names, each with its title."""
    notices = _Notices()
    notices.feed(page)
    if not notices.packages or not any(package["texts"] for package in notices.packages):
        raise Wrong("the notices of Rust's standard library are written in another way than they were")
    own = "".join(part if isinstance(part, str) else f"\n{part[0]}\n\n{part[1]}\n" for part in notices.own)
    own = re.sub(r"\n{3,}", "\n\n", "\n".join(line.rstrip() for line in own.splitlines())).strip()
    holders = re.search(r"^Copyright: (.+)$", own, re.M)
    if holders is None:
        raise Wrong("the notices of Rust's standard library do not say whose it is")
    works = [{
        "id": "rust-std", "name": "The Rust Standard Library", "licence": "Apache-2.0 OR MIT",
        "holders": [holders[1]], "purpose": purpose, "group": "foundation",
        "texts": [("COPYRIGHT-library.html", own), *licences], "page": "https://www.rust-lang.org",
        "source": "https://github.com/rust-lang/rust", "people": "https://thanks.rust-lang.org",
    }]
    for package in notices.packages:
        said = " ".join("".join(package["said"]).split())
        fields = dict(zip(*[iter(re.split(r"\b(URL|Authors|License|Notices): ?", said)[1:])] * 2))
        licence, authors = fields.get("License", "").strip(), fields.get("Authors", "").strip()
        # Of a package without a text of its own, the page says no more than this.
        texts = package["texts"] or [("COPYRIGHT-library.html", said)]
        works.append({
            "id": f"rust-std:{package['name']}@{package['version']}", "of": "rust-std",
            "name": package["name"], "version": package["version"], "group": "library",
            "licence": re.sub(r"\s*/\s*", " OR ", licence),
            "texts": texts,
            "holders": holders_of([text for _, text in texts]) or ([authors] if authors else None),
            "source": f"https://crates.io/crates/{package['name']}/{package['version']}",
        })
    return works


# --- A file that has the licences of several works, each under its name between two lines.

def sections(text: str) -> dict:
    """The texts of such a file by the names they stand under."""
    line = "=" * 80
    parts = re.split(rf"^{line}\n((?:(?!=)[^\n]+\n){{1,3}}){line}\n", text.replace("\r\n", "\n"), flags=re.M)
    return {" ".join(name.split()): body.strip() for name, body in zip(parts[1::2], parts[2::2])}


# --- The works that a product's own table names (works.toml), as no list of Cargo or NuGet has them.

def host_of(target: str) -> str:
    return "windows" if "windows" in target else "macos" if "apple" in target else "linux"


def is_in(work: dict, of: str, host: str) -> bool:
    """Whether the package of a product for a host has the work: `of` and `on` of its table say so, and
    both leave it in where they are left out. An `on` may be of one product alone, as in dsl:windows."""
    return of in work.get("of", [of]) and ("on" not in work or host in work["on"] or f"{of}:{host}" in work["on"])


def hand_works(table: list, of: str, host: str, text, pinned: dict, offers: dict, changes: str) -> list:
    """The works of the table that a package has. `text` gives a text by its name in the table, with its
    title; `pinned` has the revisions that addresses name; `offers` say where the source of a work is, each
    when it is asked; `changes` is the address that the folder of our changes to a work goes after."""
    found = []
    for work in table:
        if not is_in(work, of, host):
            continue
        one = {key: work[key] for key in ("id", "name", "version", "group", "licence", "holders", "purpose", "page", "more")
               if key in work}
        one["texts"] = [text(work, name) for name in work["text"]]
        for key in ("source", "people"):
            if key in work:
                one[key] = re.sub(r"\{(\w+)\}", lambda name: pinned[name[1]], work[key])
        if "changes" in work:
            one["changes"] = changes + work["changes"]
        if "offer" in work:
            one["offer"] = offers[work["offer"]]()
        found.append(one)
    return found


# --- The NOTICE.xml.gz of an Android image.

def android_works(files: list) -> list:
    """What the notices of an Android image list: a work for each licence text, with the modules that
    have it. `files` are the contents of its NOTICE.xml.gz files, one for each partition."""
    import xml.etree.ElementTree as tree
    modules, contents = {}, {}
    for partition, packed in enumerate(files):
        for one in tree.fromstring(gzip.decompress(packed) if packed[:2] == b"\x1f\x8b" else packed):
            # A number of one file means another text in the next.
            key = (partition, one.get("contentId"))
            if one.tag == "file-name":
                name = one.get("lib") or (one.text or "").strip().rsplit("/", 1)[-1]
                names = modules.setdefault(key, [])
                if name and name not in names:
                    names.append(name)
            elif one.tag == "file-content":
                contents[key] = (one.text or "").strip("\n")
    works = {}
    for key, names in modules.items():
        text = contents.get(key)
        if text is None:
            raise Wrong(f"the image's notices name {', '.join(names[:3])} and have no licence of it")
        # One text that two partitions have stands once.
        known = works.setdefault(text, [])
        known += [name for name in names if name not in known]
    if not works:
        raise Wrong("the image's notices list nothing")
    found = []
    for text, names in works.items():
        names.sort(key=str.casefold)
        shown = names[0] if len(names) == 1 else f"{names[0]} (+{len(names) - 1})"
        found.append({
            "id": f"android:{len(found)}", "name": shown, "licence": "", "group": "library",
            "texts": [("NOTICE", text)], "holders": holders_of([text]) or None, "about": ", ".join(names),
        })
    found.sort(key=lambda work: work["name"].casefold())
    return found


# --- The two files.

def licence_name(expression: str) -> str:
    """The expression with each licence by its own name, and its OR, AND and WITH as they are."""
    def named(word):
        if word[0] in NAMES:
            return NAMES[word[0]]
        raise Wrong(f"\"{expression}\" has {word[0]}, whose name listing.py does not know")
    return re.sub(r"\b(?!(?:OR|AND|WITH)\b)[\w.+-]+", named, expression)


def purposes() -> dict:
    return json.loads((HERE / "purposes.json").read_text(encoding="utf-8"))


def write(folder: Path, product: str, works: list):
    """Writes the two files for the package of `product`."""
    told = purposes()
    known, entries, places, packed, at = set(), [], {}, [], 0
    for work in works:
        name, extra = work.get("name"), set(work) - FIELDS
        if extra or not name or not work.get("texts"):
            raise Wrong(f"{name or work}: " + (f"the list has no {', '.join(sorted(extra))}" if extra else
                                               "a work has a name and the text of its licence"))
        if work["id"] in known:
            raise Wrong(f"{work['id']} is in the list twice")
        known.add(work["id"])
        if work.get("group", "library") not in GROUPS:
            raise Wrong(f"{name}: there is no group {work['group']}")
        if work.get("purpose") and work["purpose"] not in told:
            raise Wrong(f"{name}: purposes.json has no {work['purpose']}")
        if re.search(r"\bL?GPL|MS-RL|APSL", work["licence"]) and not fits(work["licence"], ALLOWED) \
                and not work.get("offer"):
            raise Wrong(f"{name} is under {work['licence']}, and nothing says where its source is")
        for field in ("page", "source", "people", "changes"):
            if work.get(field) and https(work[field]) != work[field]:
                raise Wrong(f"{name}: its {field} is no https address: {work[field]}")
        texts = []
        for title, text in work["texts"]:
            if not text.strip():
                raise Wrong(f"{name}: its {title} is empty")
            if text not in places:
                member = gzip.compress((text.rstrip("\n") + "\n\n").encode("utf-8"), 9, mtime=0)
                places[text] = (at, len(member))
                packed.append(member)
                at += len(member)
            texts.append({"title": title, "at": places[text][0], "size": places[text][1]})
        holders = holders_of([text for _, text in work["texts"]]) if "holders" not in work else work["holders"]
        entry = {
            "id": work["id"], "name": name, "version": work.get("version", ""), "group": work.get("group", "library"),
            "of": work.get("of", ""), "licence": work["licence"], "licence_name": licence_name(work["licence"]),
            "holders": holders or [], "purpose": told[work["purpose"]] if work.get("purpose") else {},
            "about": work.get("about", ""), "page": work.get("page", ""), "source": work.get("source", ""),
            "people": work.get("people", ""), "changes": work.get("changes", ""), "offer": work.get("offer", ""),
            "more": work.get("more", ""), "texts": texts,
        }
        entries.append({key: value for key, value in entry.items() if value})
    for work in works:
        if work.get("of") and work["of"] not in known:
            raise Wrong(f"{work['name']} is a part of {work['of']}, which is not in the list")
    folder.mkdir(parents=True, exist_ok=True)
    (folder / TEXTS).write_bytes(b"".join(packed))
    (folder / LIST).write_text(
        json.dumps({"format": FORMAT, "product": product, "works": entries}, ensure_ascii=False, indent=0) + "\n",
        encoding="utf-8", newline="\n")


def load(folder: Path) -> dict:
    """What `write` wrote, for a test to look at."""
    return json.loads((folder / LIST).read_text(encoding="utf-8"))


def text_at(folder: Path, place: dict) -> str:
    packed = (folder / TEXTS).read_bytes()[place["at"]:place["at"] + place["size"]]
    return gzip.decompress(packed).decode("utf-8")


def fail(why: Wrong):
    """Ends the generator with what is wrong."""
    sys.exit("\n".join(f"licences: {line}" for line in str(why).splitlines()))
