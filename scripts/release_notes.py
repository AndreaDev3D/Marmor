#!/usr/bin/env python3
"""Release notes from the changelog, for .github/workflows/release.yml.

    python3 scripts/release_notes.py 0.8.0            # print the notes of that version
    python3 scripts/release_notes.py --check 0.8.0    # every place that names the version agrees
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://github.com/AndreaDev3D/Marmor"
FOOTER = f"""
### Good to know

- Baking is much faster in the downloaded programs than through npm, where textures also stop at 2048 px and texture folders are not available.
- Photographs, painting and baking run on the processor. A photograph of a large model takes from seconds to a few minutes; a preview takes milliseconds.

### Get it

```bash
npx -y marmor-3d@latest --version
npx -y marmor-3d@latest skills --install   # the skills, for your AI agent
```

Or download the archive for your system below and unpack it: Windows, macOS (Apple silicon and Intel) or Linux. Each holds `marmor` and `marmor-mcp`. They are not code-signed, so Windows and macOS may ask you to confirm the first start.
"""


def read(path):
    return (ROOT / path).read_text(encoding="utf-8")


def section(version):
    """The changelog's text for one version, without its heading."""
    m = re.search(rf"^## {re.escape(version)}\b[^\n]*\n(.*?)(?=^## |\Z)", read("CHANGELOG.md"), re.M | re.S)
    return m[1].strip() if m else None


def versions():
    crate = r'^version = "([^"]+)"'
    found = {p: re.search(crate, read(p), re.M)[1] for p in ("Cargo.toml", "crates/marmor-print/Cargo.toml")}
    for p in ("package.json", ".claude-plugin/plugin.json"):
        found[p] = json.loads(read(p))["version"]
    for v in re.findall(r'class="version"[^>]*>([^<]+)<|>Version ([\d.]+)', read("site/index.html")):
        found["site/index.html (footer)" if v[1] else "site/index.html (header)"] = v[0] or v[1]
    for name, v in re.findall(r'name = "(marmor-[a-z]+)"\nversion = "([^"]+)"', read("Cargo.lock").replace("\r\n", "\n")):
        found[f"Cargo.lock ({name})"] = v
    return found


def notes(version):
    text = section(version)
    # Links to files of the repository point at the tag.
    text = re.sub(r"\]\((?!https?:|#)([^)]+)\)", rf"]({REPO}/blob/v{version}/\1)", text)
    # GitHub shows every line break in a release as one, so wrapped lines are joined; fences and
    # nested lists keep theirs.
    parts = re.split(r"(^ *```.*?^ *```$)", text, flags=re.M | re.S)
    parts[::2] = [re.sub(r"(?<=\S)\n *(?![-*#>|\s]|\d+\. )(?=\S)", " ", p) for p in parts[::2]]
    text = "".join(parts)
    lead, _, rest = text.partition("\n\n")
    if lead.startswith(("- ", "#")):
        lead, rest = "", text
    site = "**[See the pictures on the website](https://andreadev3d.github.io/Marmor/)**"
    return "\n\n".join(x for x in (lead, site, "### What's new", rest.strip()) if x) + "\n" + FOOTER


def main():
    args = [a for a in sys.argv[1:] if a != "--check"]
    if len(args) != 1:
        sys.exit(__doc__)
    version = args[0]
    wrong = [f"{where} says {v}" for where, v in versions().items() if v != version]
    if not section(version):
        wrong.append(f"CHANGELOG.md has no section '## {version}'")
    if wrong:
        sys.exit(f"Not ready to release {version}:\n  " + "\n  ".join(wrong))
    if "--check" in sys.argv:
        print(f"{version}: {len(versions())} version numbers and the changelog agree")
    else:
        sys.stdout.reconfigure(encoding="utf-8", newline="\n")
        print(notes(version))


main()
