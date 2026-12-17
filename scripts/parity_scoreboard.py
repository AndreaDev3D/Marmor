"""Recount the statuses in docs/reference/blender-parity.md and rewrite its scoreboard.

    python scripts/parity_scoreboard.py          rewrite the scoreboard in place
    python scripts/parity_scoreboard.py --check  exit 1 if the scoreboard is out of date

A row counts when its third cell is Full, Partial or Missing; N/A rows are skipped. Only the numbered
sections are counted, and section 10 (features Marmor has and Blender lacks) is left out.
"""
import re
import sys
from pathlib import Path

DOC = Path(__file__).resolve().parent.parent / "docs" / "reference" / "blender-parity.md"
STATUSES = ("Full", "Partial", "Missing")


def scoreboard(src: str) -> str:
    section, counts, order = None, {}, []
    for line in src.splitlines():
        heading = re.match(r"^## (\d+)\. (.+)$", line)
        if heading:
            section = None if heading.group(1) == "10" else heading.group(2)
            continue
        if line.startswith("## "):
            section = None
        if not section or not line.startswith("|") or line.startswith(("| ---", "| Blender")):
            continue
        cells = [c.strip() for c in re.split(r"(?<!\\)\|", line.strip().strip("|"))]
        if len(cells) < 3 or cells[2] not in (*STATUSES, "N/A"):
            raise SystemExit(f"row without a status in '{section}': {line[:100]}")
        if cells[2] == "N/A":
            continue
        if section not in counts:
            counts[section] = dict.fromkeys(STATUSES, 0)
            order.append(section)
        counts[section][cells[2]] += 1

    def covered(c):
        share = 100 * (c['Full'] + 0.5 * c['Partial']) / sum(c.values())
        return f"{min(99, round(share)) if share < 100 else 100}%"

    rows = ["| Area | Full | Partial | Missing | Covered |", "| --- | --- | --- | --- | --- |"]
    total = dict.fromkeys(STATUSES, 0)
    for name in order:
        c = counts[name]
        for key in STATUSES:
            total[key] += c[key]
        rows.append(f"| {name} | {c['Full']} | {c['Partial']} | {c['Missing']} | {covered(c)} |")
    rows.append(f"| **All areas** | **{total['Full']}** | **{total['Partial']}** | **{total['Missing']}** | **{covered(total)}** |")
    note = f'{sum(total.values())} Blender features are compared. "Covered" counts a full feature as 1 and a partial one as one half.'
    return "<!-- scoreboard:start -->\n" + "\n".join(rows) + "\n\n" + note + "\n<!-- scoreboard:end -->"


def main() -> int:
    src = DOC.read_text(encoding="utf-8")
    new = re.sub(r"<!-- scoreboard:start -->.*?<!-- scoreboard:end -->", lambda _: scoreboard(src), src, flags=re.S)
    if "--check" in sys.argv:
        if new != src:
            print("scoreboard is out of date: run python scripts/parity_scoreboard.py")
            return 1
        print("scoreboard is up to date")
        return 0
    DOC.write_text(new, encoding="utf-8", newline="\n")
    print(new[new.index("<!-- scoreboard:start -->"):new.index("<!-- scoreboard:end -->")])
    return 0


if __name__ == "__main__":
    sys.exit(main())
