#!/usr/bin/env python3
"""Photograph every smart material and write docs/reference/materials.md.

    python scripts/material_catalogue.py path/to/marmor [--text] [name or family ...]

Takes a few minutes. `--text` rewrites only the page; names or families redo only their pictures.
Needs Pillow for the pictures.
"""
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SHEETS = ROOT / "assets" / "materials"
PAGE = ROOT / "docs" / "reference" / "materials.md"
SHOTS = Path(tempfile.gettempdir()) / "marmor-materials"
PX, SHOT_PX, COLUMNS = 220, 440, 6

HEAD = """# Materials

{count} materials for [`smart_mat("name")`](language-and-formats.md#painting), photographed with `--view iso+photo` as they are, without any setting. The same list as text: `marmor spec --topic materials_list`. Which one to take, and how to make it look right: the [`marmor-materials`](../../skills/marmor-materials/SKILL.md) skill.

```text
door = box(0.9, 0.05, 2.1) | bevel(all, 0.004, 2) | smart_mat("oak", color="#8A6239", age=0.3, scale="real")
bake(resolution=2048)
```

- `color=` changes the main colour, `color2=` the second one where the table names it. `age=0` is new, 0.5 usual, 1 a ruin.
- **Size** is the diagonal of an object on which the features have the size they have in life. By default they grow and shrink with the part; `scale="real"` keeps them true.
- Glass, liquids, gems and lamps are drawn from their values and are never baked.

This page is written by `scripts/material_catalogue.py`.
"""


def library():
    """(family, name, size, about) in order, from the source."""
    text = (ROOT / "crates/marmor-core/src/materials.rs").read_text(encoding="utf-8")
    return re.findall(r'^    e\("([^"]+)", "([^"]+)", ([0-9.]+), "([^"]+)"\)', text, re.M)


def file_name(family):
    return family.replace(" ", "-") + ".jpg"


def photo(exe, name):
    script = SHOTS / f"{name}.marmor"
    shape = "box(0.44, 0.32, 0.08) | bevel(all, 0.012, 3) | add(sphere(0.13, 64, rings=32), at=(0, 0, 0.155)) | smooth(35)"
    cmd = [exe, "eval", "--strict", "--scene", "--render", str(SHOTS / f"{name}.png"), "--view", "iso+photo=64", "--size", str(SHOT_PX), str(script)]
    for tail in ("\nbake(resolution=1024)\n", "\n"):
        script.write_text(f'units("m")\nball = {shape} | smart_mat("{name}"){tail}', encoding="utf-8")
        run = subprocess.run(cmd, capture_output=True, text=True)
        if run.returncode == 0 or "see-through" not in run.stdout + run.stderr:
            break
    if run.returncode:
        sys.exit(f"{name}: {(run.stdout + run.stderr)[:400]}")


def sheet(family, names):
    from PIL import Image, ImageDraw, ImageFont

    try:
        font = ImageFont.truetype("DejaVuSans.ttf", 13)
    except OSError:
        font = ImageFont.truetype("arial.ttf", 13)
    cols = min(COLUMNS, len(names))
    pic = Image.new("RGB", (cols * PX, -(-len(names) // cols) * (PX + 22)), "white")
    draw = ImageDraw.Draw(pic)
    for k, name in enumerate(names):
        x, y = k % cols * PX, k // cols * (PX + 22)
        pic.paste(Image.open(SHOTS / f"{name}.png").convert("RGB").resize((PX, PX), Image.LANCZOS), (x, y))
        draw.text((x + 6, y + PX + 2), name, fill=(20, 20, 20), font=font)
    SHEETS.mkdir(parents=True, exist_ok=True)
    pic.save(SHEETS / file_name(family), quality=84, optimize=True)


def page(lib, families):
    out = [HEAD.format(count=len(lib))]
    for family in families:
        out.append(f"\n## {family[0].upper() + family[1:]}\n\n![{family}](../../assets/materials/{file_name(family)})\n\n| Name | What it is | Size |\n|---|---|---|")
        out += [f"| `{n}` | {about[0].upper() + about[1:]} | {size} m |" for f, n, size, about in lib if f == family]
    PAGE.write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    text_only = "--text" in args
    exe, *want = [a for a in args if a != "--text"]
    lib = library()
    families = list(dict.fromkeys(f for f, *_ in lib))
    if not text_only:
        SHOTS.mkdir(exist_ok=True)
        todo = [n for f, n, *_ in lib if not want or n in want or f in want]
        with ThreadPoolExecutor(int(os.environ.get("JOBS", "3"))) as pool:
            list(pool.map(lambda n: photo(exe, n), todo))
        for f in families:
            names = [n for g, n, *_ in lib if g == f]
            if any(n in todo for n in names):
                sheet(f, names)
    page(lib, families)
    print(f"{PAGE.relative_to(ROOT)}: {len(lib)} materials in {len(families)} families")


if __name__ == "__main__":
    main()
