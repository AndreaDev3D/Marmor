#!/usr/bin/env python3
"""Whole agent sessions: a fresh Claude Code agent builds the same asset with bpy or with Marmor.

The older suites count one to three direct API calls per part. Here an agent works as it does for a
user: it reads documentation, writes scripts, looks at pictures, repairs, and stops when it is
satisfied. Every token is counted by kind (new input, cache writes, cache reads, thinking, output),
because in a long session the input is read again on every turn.

    python bench/eval_agent_sessions.py run --out <folder> --blender <blender> --marmor <marmor> \
        --assets goblet,chandelier,throne --arms bpy,marmor --runs 3 --jobs 2
    python bench/eval_agent_sessions.py judge --out <folder> --blender <blender>
    python bench/eval_agent_sessions.py table bench/results/agent_sessions.jsonl

Each run gets an empty folder and a new session: no memory, no user settings, no skills, no MCP
server, the same four tools. Only the paragraph about the modelling program differs. `marmor` is on
the PATH of its arm only, `blender` on the PATH of the other. Needs the `claude` command line.

`judge` photographs every model with one neutral Blender scene (agent_sessions_shoot.py) and shows the two models of a
pair to fresh judges as A and B, each judge once in either order. The judges never hear which program made what.
"""
import argparse, json, os, re, shutil, statistics, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

INPUT_PRICE = {"claude-opus-5-5": 4.0}  # USD per million new input tokens; weighted tokens = cost / this price
RESULTS = Path(__file__).with_name("results") / "agent_sessions.jsonl"

ASSETS = {
    "goblet": "an ornate medieval goblet, about 0.22 m tall: a silver bowl with a gold rim and a hollow inside, "
              "a turned stem with a knop in the middle, a round stepped foot, six red gems in gold settings around "
              "the bowl, and a band of raised leaves below them",
    "chandelier": "a wrought-iron chandelier, about 1 m across and 1.2 m tall with its chain: a ceiling plate, a chain "
                  "of separate links, a turned central column, eight S-shaped arms with scrolls, a drip pan and a "
                  "candle with a flame on each arm, and an iron ring that ties the arms together",
    "throne": "a gothic throne, about 2 m tall and 0.9 m wide: a high back with a pointed arch and openwork tracery, "
              "two pinnacles on the back posts, carved armrests on turned supports, four square legs with a plinth, "
              "and a red velvet cushion on the seat and on the back, in dark oak with gold trim",
}

# Objects that are built after a picture instead of a description: it lies in the agent's folder as reference.jpg.
PICTURES = {"furnace": Path(__file__).parents[1] / "site/assets/gallery/furnace-ref.webp"}
ASSETS |= {"furnace": "the machine in the picture `reference.jpg` (front, side, top and isometric view, with a scale bar)"}
MATCH = """
- Match the picture: the parts, their shapes, proportions, places and colours, on the sides you can see. The front faces
  +Z in the .glb, which is -Y while you model."""

TASK = """Model {what}.

What is asked:
- One file `model.glb` in the current folder: real size in metres, standing upright on the ground, centred.{match}
- Game ready: at most 60,000 triangles, clean closed parts, smooth shading where a surface is round.
- Materials with fitting colour, metalness and roughness for every part. No image textures needed.
- Look at pictures of your model while you work, and improve it until you would show it to a client.

{tool}

Work only in the current folder. Write files with the Write and Edit tools: the shell runs only the modelling program and
simple file commands (ls, cat, head, tail, grep, sed, cp, mv, mkdir), no here-documents and no other interpreters.
Nobody can answer questions. When you are done, reply with one line."""

TOOL = {
    "bpy": "Use Blender's Python (bpy). Blender {version} is installed; run your scripts without a window: "
           "`blender -b --factory-startup -P script.py`.",
    "marmor": "Use Marmor, a program that builds 3D models from short scripts. `marmor` {version} is installed: "
              "`marmor spec` prints the language, `marmor spec --topic <name>` and `marmor skills <name>` go deeper, "
              "`marmor eval --scene --strict --out model.glb --render view.png script.marmor` builds.",
}

ALLOWED = ["Read", "Write", "Edit"] + [f"Bash({c}:*)" for c in (
    "blender", "marmor", "ls", "cat", "head", "tail", "grep", "sed", "wc", "mkdir", "cp", "mv", "rm", "echo", "cd", "find", "sleep")]


def program_version(path):
    out = subprocess.run([path, "--version"], capture_output=True, text=True, encoding="utf8", errors="replace").stdout
    return re.search(r"\d+\.\d+(\.\d+)?", out).group(0)


def reference(asset, folder):
    from PIL import Image
    Image.open(PICTURES[asset]).convert("RGB").save(folder / "reference.jpg", quality=92)


def run(job):
    asset, arm, k, a = job
    name = f"{asset}_{arm}_{k}"
    home = Path(a.out).resolve() / name
    if (home / "record.json").exists():
        return json.loads((home / "record.json").read_text(encoding="utf8"))
    shutil.rmtree(home, ignore_errors=True)
    work, tools = home / "work", home / "bin"
    work.mkdir(parents=True), tools.mkdir()
    if asset in PICTURES:
        reference(asset, work)
    program = {"bpy": a.blender, "marmor": a.marmor, "marmor-dev": a.marmor_dev}[arm]
    kind = arm.split("-")[0]
    version = program_version(program)
    command = tools / {"bpy": "blender", "marmor": "marmor"}[kind]
    command.write_text(f'#!/bin/sh\nexec "{Path(program).as_posix()}" "$@"\n', encoding="utf8", newline="\n")
    command.chmod(0o755)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "MARMOR"))}
    env["PATH"] = str(tools) + os.pathsep + env["PATH"]
    env["MARMOR_CACHE"] = "off"
    prompt = TASK.format(what=ASSETS[asset], match=MATCH if asset in PICTURES else "", tool=TOOL[kind].format(version=version))
    argv = [a.claude, "-p", "--model", a.model, "--effort", a.effort, "--setting-sources", "project", "--strict-mcp-config",
            "--disable-slash-commands", "--no-session-persistence", "--tools", "Bash,Read,Write,Edit",
            "--allowedTools", ",".join(ALLOWED), "--permission-mode", "dontAsk", "--max-budget-usd", str(a.budget),
            "--output-format", "stream-json", "--verbose"]
    t0 = time.time()
    with open(home / "log.jsonl", "w", encoding="utf8") as log, open(home / "err.txt", "w", encoding="utf8") as err:
        subprocess.run(argv, input=prompt, stdout=log, stderr=err, cwd=work, env=env, text=True, encoding="utf8", timeout=a.timeout)
    rec = record(home, asset, arm, k, a, version, time.time() - t0)
    (home / "record.json").write_text(json.dumps(rec), encoding="utf8")
    return rec


def text_of(content):
    if isinstance(content, str):
        return content
    return "\n".join(c.get("text", "") for c in content or [] if isinstance(c, dict))


def record(home, asset, arm, k, a, version, seconds):
    """What a session cost and what came out, without paths or session names."""
    calls, errors, uses, end = {}, 0, {}, {}
    docs = scripts = pictures = 0
    for line in open(home / "log.jsonl", encoding="utf8"):
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if m.get("type") == "result":
            end = m
        for c in (m.get("message") or {}).get("content") or [] if m.get("type") in ("assistant", "user") else []:
            if not isinstance(c, dict):
                continue
            if c.get("type") == "tool_use":
                uses[c["id"]] = c
                calls[c["name"]] = calls.get(c["name"], 0) + 1
                scripts += len(str(c["input"].get("content", ""))) + len(str(c["input"].get("new_string", "")))
                pictures += c["name"] == "Read" and str(c["input"].get("file_path", "")).lower().endswith((".png", ".jpg"))
            if c.get("type") == "tool_result":
                said, use = text_of(c.get("content")), uses.get(c.get("tool_use_id"), {})
                errors += bool(c.get("is_error")) or bool(re.search(r"^(ERR|Traceback|Error:)|\bError: |^ERROR", said, re.M))
                cmd = str(use.get("input", {}).get("command", ""))
                docs += len(said) if re.search(r"marmor (spec|skills|--help|help)|help\(|dir\(|__doc__|bl_rna", cmd) else 0
    u = next((v for n, v in (end.get("modelUsage") or {}).items() if a.model in (n, v.get("canonicalModel"))), {})
    rec = dict(suite="agent_sessions", date=time.strftime("%Y-%m-%d"), arm=arm, tool_version=version, model=a.model, effort=a.effort,
               asset=asset, run=k, ended=end.get("subtype", "no result"), turns=end.get("num_turns"),
               input_new=u.get("inputTokens", 0), cache_write=u.get("cacheCreationInputTokens", 0), cache_read=u.get("cacheReadInputTokens", 0),
               output=u.get("outputTokens", 0), thinking=u.get("thinkingTokens", 0), cost_usd=round(u.get("costUSD", 0), 4),
               tool_calls=calls, pictures_seen=pictures, failed_calls=errors, refused_calls=len(end.get("permission_denials") or []),
               script_chars=scripts, doc_chars=docs, wall_s=round(seconds))
    rec["model_file"] = check(home / "work" / "model.glb")
    return rec


def check(path):
    """Triangles, size and faults of the exported file, measured without either program."""
    if not path.exists():
        return None
    import numpy as np, trimesh
    from scipy.sparse import coo_matrix
    from scipy.sparse.csgraph import connected_components
    from scipy.spatial import cKDTree
    # one mesh with several materials is several primitives: only together they are closed
    scene = trimesh.load(path, force="scene", process=False, merge_primitives=True)
    raw = path.read_bytes()
    head = json.loads(raw[20:20 + int.from_bytes(raw[12:16], "little")])
    colours = {p.get("material") for m in head["meshes"] for p in m["primitives"]}
    tris = open_edges = crowded = flat = 0
    low, high = np.full(3, np.inf), np.full(3, -np.inf)
    for node in scene.graph.nodes_geometry:
        at, geo = scene.graph[node]
        g = scene.geometry[geo]
        if not hasattr(g, "faces"):
            continue
        p = trimesh.transform_points(g.vertices, at)
        low, high = np.minimum(low, p.min(0)), np.maximum(high, p.max(0))
        # weld by distance: a .glb splits corners at hard edges and UV borders, and stores 32-bit numbers,
        # so a small part away from its origin is less exact than its own size suggests
        v = np.asarray(g.vertices, float)
        near = max(np.ptp(v, axis=0).max() * 1e-6, np.abs(v).max() * 4 * np.finfo(np.float32).eps, 1e-12)
        pairs = cKDTree(v).query_pairs(near, output_type="ndarray")
        weld = connected_components(coo_matrix((np.ones(len(pairs)), pairs.T), shape=(len(v), len(v))), directed=False)[1]
        f = weld[g.faces]
        whole = (f[:, 0] != f[:, 1]) & (f[:, 1] != f[:, 2]) & (f[:, 2] != f[:, 0])
        flat += int((~whole).sum())
        f = f[whole]
        tris += len(g.faces)
        e = np.sort(np.concatenate([f[:, [0, 1]], f[:, [1, 2]], f[:, [2, 0]]]), axis=1)
        n = np.unique(e, axis=0, return_counts=True)[1]
        open_edges += int((n == 1).sum())
        crowded += int((n > 2).sum())
    return dict(triangles=tris, parts=len(scene.graph.nodes_geometry), materials=len(colours), kilobytes=path.stat().st_size // 1024,
                size_m=[round(float(x), 3) for x in high - low], lowest_m=round(float(low[1]), 4),
                open_edges=open_edges, crowded_edges=crowded, collapsed_triangles=flat)


JUDGE_PICTURE = """
The order came with the picture reference.jpg: look at it first and compare both works with it, part by part. Judge form, parts
and colours; painted wear, rust and outlines of the drawing were not ordered.
"""

JUDGE = """Two 3D artists got the same order: "{what}".{picture}
The pictures A_a.png to A_d.png show the work of artist A, B_a.png to B_d.png the work of artist B, both under the same
light: front three-quarter, front, back from above, close-up. Look at all eight. Look for missing or wrong parts, parts that
float or cut into each other, facets on round surfaces, poor proportions, and the level of detail and finish.

Answer with one line of JSON and nothing else, scores from 0 to 10:
{{"A": {{"order": _, "shape": _, "detail": _, "finish": _}}, "B": {{"order": _, "shape": _, "detail": _, "finish": _}}, "better": "A" or "B" or "equal", "why": "<at most 40 words>"}}
order = everything that was asked for is there; shape = proportions and form; detail = richness; finish = clean surfaces and joints, materials."""


def judge(a):
    out = Path(a.out).resolve()
    shoot = Path(__file__).with_name("agent_sessions_shoot.py").resolve()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "MARMOR"))}
    pairs = []
    for home in sorted(out.glob("*_bpy_*")):
        asset, _, k = home.name.rsplit("_", 2)
        for other in sorted(h for h in out.glob(f"{asset}_marmor*_{k}")):
            homes = {"bpy": home, other.name.rsplit("_", 2)[1]: other}
            if not all((h / "work" / "model.glb").exists() for h in homes.values()):
                print(f"{home.name}, {other.name}: a model is missing, nothing to compare", file=sys.stderr)
                continue
            for h in homes.values():
                if not (h / "shot_d.png").exists():
                    subprocess.run([a.blender, "-b", "--factory-startup", "-P", str(shoot), "--", str(h / "work" / "model.glb"), str(h / "shot")],
                                   capture_output=True, check=True)
            pairs += [(asset, int(k), homes, m, turned) for m in a.judges.split(",") for turned in (False, True)]

    def ask(job):
        asset, k, homes, model, turned = job
        room = out / "judges" / f"{asset}_{'_'.join(homes)}_{k}_{model}_{int(turned)}"
        shutil.rmtree(room, ignore_errors=True)
        room.mkdir(parents=True)
        if asset in PICTURES:
            reference(asset, room)
        seat = dict(zip("BA" if turned else "AB", homes))
        for letter, arm in seat.items():
            for v in "abcd":
                shutil.copy(homes[arm] / f"shot_{v}.png", room / f"{letter}_{v}.png")
        end = json.loads(subprocess.run(
            [a.claude, "-p", "--model", model, "--effort", "medium", "--setting-sources", "project", "--strict-mcp-config", "--disable-slash-commands",
             "--no-session-persistence", "--tools", "Read", "--allowedTools", "Read", "--permission-mode", "dontAsk", "--output-format", "json"],
            input=JUDGE.format(what=ASSETS[asset], picture=JUDGE_PICTURE if asset in PICTURES else ""), capture_output=True, cwd=room, env=env, text=True, encoding="utf8", check=True).stdout)
        said = json.loads(re.search(r"\{.*\}", end["result"], re.S).group(0))
        return dict(suite="agent_sessions_judge", asset=asset, run=k, judge=model, seat=seat, better=seat.get(said["better"], "equal"),
                    scores={arm: said[letter] for letter, arm in seat.items()}, why=said.get("why", ""), cost_usd=round(end.get("total_cost_usd", 0), 4))

    with ThreadPoolExecutor(a.jobs) as pool, open(out / "judged.jsonl", "w", encoding="utf8", newline="\n") as f:
        for rec in pool.map(ask, pairs):
            f.write(json.dumps(rec) + "\n")
            print(json.dumps(rec), flush=True)


def table(path):
    """Written briefs and briefs with a picture are different tests: one set of tables each."""
    every = [json.loads(l) for l in open(path, encoding="utf8")]
    for title, wanted in (("Written brief only", lambda x: x["asset"] not in PICTURES), ("Brief with a reference picture", lambda x: x["asset"] in PICTURES)):
        part = [r for r in every if wanted(r)]
        if part:
            print(f"\n## {title}\n")
            tables([r for r in part if r["suite"] == "agent_sessions"], [r for r in part if r["suite"] == "agent_sessions_judge"])


def tables(rows, votes):
    weighted = lambda x: x["cost_usd"] / INPUT_PRICE[x["model"]] * 1e6
    names = lambda r: [*(n := list(dict.fromkeys(x["asset"] for x in r))), *([None] if len(n) > 1 else [])]
    print("| Asset | Tool | Runs | Turns | New input + cache writes | Cache reads | Output (thinking) | Failed calls | Weighted tokens | Cost |")
    print("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    med = lambda r, f: statistics.median(f(x) for x in r)
    for asset in names(rows):
        for arm in dict.fromkeys(r["arm"] for r in rows):
            r = [x for x in rows if x["arm"] == arm and asset in (None, x["asset"])]
            if r:
                print(f"| {asset or 'all'} | {arm} | {len(r)} | {med(r, lambda x: x['turns']):g} | {med(r, lambda x: x['input_new'] + x['cache_write']):,.0f} | "
                      f"{med(r, lambda x: x['cache_read']):,.0f} | {med(r, lambda x: x['output']):,.0f} ({med(r, lambda x: x['thinking']):,.0f}) | "
                      f"{med(r, lambda x: x['failed_calls']):g} | {med(r, weighted):,.0f} | ${med(r, lambda x: x['cost_usd']):.2f} |")
    print("\nMedians per run, list prices. Weighted tokens: every kind of token by its price, in new input tokens.")
    print("\n| Tool | Mean weighted tokens | Mean cost | Mean turns | Mean seconds | Models with open edges | Over 60,000 triangles |")
    print("|---|---:|---:|---:|---:|---:|---:|")
    for arm in dict.fromkeys(r["arm"] for r in rows):
        r = [x for x in rows if x["arm"] == arm]
        mean = lambda f: statistics.mean(f(x) for x in r)
        bad = lambda f: f"{sum(f(x['model_file']) for x in r if x['model_file'])} of {len(r)}"
        print(f"| {arm} | {mean(weighted):,.0f} | ${mean(lambda x: x['cost_usd']):.2f} | {mean(lambda x: x['turns']):.1f} | {mean(lambda x: x['wall_s']):.0f} | "
              f"{bad(lambda f: f['open_edges'] > 0)} | {bad(lambda f: f['triangles'] > 60_000)} |")
    for pair in dict.fromkeys(tuple(sorted(v["scores"])) for v in votes):
        mine = [v for v in votes if tuple(sorted(v["scores"])) == pair]
        print("\n| Blind judging | Judgements | " + " | ".join(f"{x} better" for x in pair) + " | equal |")
        print("|---|---:|" + "---:|" * (len(pair) + 1))
        for asset in names(mine):
            v = [x for x in mine if asset in (None, x["asset"])]
            print(f"| {asset or 'all'} | {len(v)} | " + " | ".join(str(sum(x["better"] == y for x in v)) for y in [*pair, "equal"]) + " |")
        print()
        for arm in pair:
            print(f"Mean scores of 10, {arm}: " + ", ".join(f"{k} {statistics.mean(x['scores'][arm][k] for x in mine):.1f}" for k in mine[0]["scores"][arm]) + "  ")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    s = p.add_subparsers(dest="do", required=True)
    r = s.add_parser("run")
    r.add_argument("--out", required=True)
    r.add_argument("--blender", default=os.environ.get("BLENDER_BIN", "blender"))
    r.add_argument("--marmor", default=shutil.which("marmor") or "target/release/marmor")
    r.add_argument("--marmor-dev", default="target/release/marmor", help="a second Marmor, for the arm marmor-dev")
    r.add_argument("--claude", default=shutil.which("claude") or "claude")
    r.add_argument("--model", default="claude-opus-5-5")
    r.add_argument("--effort", default="medium")
    r.add_argument("--assets", default=",".join(ASSETS))
    r.add_argument("--arms", default="bpy,marmor")
    r.add_argument("--runs", type=int, default=3)
    r.add_argument("--first", type=int, default=1)
    r.add_argument("--jobs", type=int, default=2)
    r.add_argument("--budget", type=float, default=6)
    r.add_argument("--timeout", type=float, default=5400)
    j = s.add_parser("judge")
    j.add_argument("--out", required=True)
    j.add_argument("--blender", default=os.environ.get("BLENDER_BIN", "blender"))
    j.add_argument("--claude", default=shutil.which("claude") or "claude")
    j.add_argument("--judges", default="claude-opus-5-5,claude-sonnet-5-6")
    j.add_argument("--jobs", type=int, default=2)
    t = s.add_parser("table")
    t.add_argument("file", nargs="?", default=str(RESULTS))
    a = p.parse_args()
    if a.do == "table":
        return table(a.file)
    if a.do == "judge":
        return judge(a)
    jobs = [(x, y, k, a) for k in range(a.first, a.first + a.runs) for x in a.assets.split(",") for y in a.arms.split(",")]
    with ThreadPoolExecutor(a.jobs) as pool:
        for rec in pool.map(run, jobs):
            print(json.dumps(rec), flush=True)


if __name__ == "__main__":
    sys.exit(main())
