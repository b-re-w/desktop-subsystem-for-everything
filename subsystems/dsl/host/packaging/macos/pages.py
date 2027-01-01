#!/usr/bin/env python3
"""Writes the installer's welcome and conclusion for macOS, in the 14 languages of setup.exe and
with its words (../windows/setup-ui/Text.cs, and those of every subsystem's setup):

    pages.py <folder>
"""

import re
import sys
from html import escape
from pathlib import Path

# In the order Text.cs gives each text in, as macOS names the languages.
LANGUAGES = ["en", "ko", "ja", "zh_CN", "zh_TW", "es", "fr", "de", "pt_BR", "ru", "it", "vi", "id", "tr"]
TITLE = "Desktop Subsystem for Linux"
STATE = "~/Library/Application Support/DSL/distros"
UNINSTALL = "sudo /usr/local/lib/dsl/packaging/uninstall.sh"
STYLE = """body{font:13px -apple-system,sans-serif;color:#1B1B1B}
h1{font-size:20px;font-weight:600;margin:0 0 12px}
p.note{color:#5D5D5D;font-size:11px}
@media (prefers-color-scheme:dark){body{color:#fff}p.note{color:#C5C5C5}}"""


def texts(source: str, name: str) -> list:
    found = re.search(rf"static string {name} => Pick\((.*?)\);\n", source, re.S)
    if not found:
        sys.exit(f"pages.py: Text.cs has no {name}")
    each = re.findall(r'"((?:[^"\\]|\\.)*)"', found.group(1))
    if len(each) != len(LANGUAGES):
        sys.exit(f"pages.py: {name} has {len(each)} languages, not {len(LANGUAGES)}")
    return [text.replace('\\"', '"').replace("\\n", "\n") for text in each]


def page(language: str, title: str, lines: list) -> str:
    body = "\n".join(lines)
    return f"""<!DOCTYPE html>
<html lang="{language.replace('_', '-')}"><head><meta charset="utf-8"><title>{escape(title)}</title><style>{STYLE}</style></head>
<body>
<h1>{escape(title)}</h1>
{body}
</body></html>
"""


def shown(text: str) -> str:
    """The text, with its commands and its folder as code."""
    return re.sub(r"(dsl (?:shell|install|list|remove &lt;[^&]*&gt;)|~/[^,.;。]*/distros)", r"<code>\1</code>", escape(text))


def main():
    folder = Path(sys.argv[1])
    here = Path(__file__).resolve().parent
    source = "\n".join(path.read_text(encoding="utf-8") for path in (
        here.parent / "windows/setup-ui/Text.cs", here.parents[4] / "apps/setup/window.mingw/Text.cs"))
    about, legal, add, ready, stay, installed, remove = (texts(source, name) for name in (
        "InstallText", "LegalAfter", "NoDistributionText", "ReadyText", "DistributionsStay",
        "SuccessInstall", "UninstallButton"))
    for at, language in enumerate(LANGUAGES):
        place = folder / f"{language}.lproj"
        place.mkdir(parents=True, exist_ok=True)
        # What DSL is, without what only setup.exe does after it.
        first = re.match(r".*?[.。]", about[at]).group(0)
        # What DSL is not, without the end of the sentence that names the licence.
        note = legal[at][legal[at].index("DSL"):]
        welcome = [f"<p>{shown(first)}</p>", f'<p class="note">{escape(note)}</p>']
        conclusion = [
            f"<p>{shown(add[at])}</p>",
            f"<p>{shown(ready[at])}</p>",
            f"<p>{shown(stay[at].replace('{0}', STATE))}</p>",
            f"<p>{escape(remove[at])}: <code>{UNINSTALL}</code></p>",
        ]
        for name, title, lines in (("welcome", TITLE, welcome), ("conclusion", installed[at], conclusion)):
            (place / f"{name}.html").write_text(page(language, title, lines), encoding="utf-8", newline="\n")


main()
