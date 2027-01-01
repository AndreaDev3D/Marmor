#!/usr/bin/env python3
"""Verify bench/surface-trim detail fixtures with strict eval, GLB/OBJ export, and 60k triangle budgets.

Pure Python 3 standard library — no Blender or third-party packages required.
Usage:
    python3 bench/verify_detail_fixtures.py /path/to/marmor
"""
import json, struct, subprocess, sys, tempfile, time
from pathlib import Path

FIXTURES = [
    ("fair-goblet.marmor", 60_000),
    ("fair-furnace.marmor", 60_000),
]


def inspect_glb(path: Path):
    data = path.read_bytes()
    magic, version, _ = struct.unpack_from("<4sII", data, 0)
    assert magic == b"glTF" and version == 2, f"Invalid GLB header in {path}"
    json_len, json_type = struct.unpack_from("<I4s", data, 12)
    assert json_type == b"JSON"
    gltf = json.loads(data[20 : 20 + json_len].decode("utf-8"))
    mesh_tris = []
    for mesh in gltf.get("meshes", []):
        t = 0
        for prim in mesh.get("primitives", []):
            acc = gltf["accessors"][prim["indices"]] if "indices" in prim else gltf["accessors"][prim["attributes"]["POSITION"]]
            t += acc["count"] // 3
        mesh_tris.append(t)
    total_tris = sum(mesh_tris[n["mesh"]] for n in gltf.get("nodes", []) if "mesh" in n)
    nodes = sum(1 for n in gltf.get("nodes", []) if "mesh" in n)
    return total_tris, nodes, len(data)


def main():
    if len(sys.argv) < 2:
        print("Usage: python3 bench/verify_detail_fixtures.py /path/to/marmor", file=sys.stderr)
        sys.exit(2)
    marmor = Path(sys.argv[1]).resolve()
    fixture_dir = Path(__file__).resolve().parent / "surface-trim"
    print(f"{'Fixture':<24} {'Build':>8} {'GLB Tris':>10} {'Budget':>8} {'Nodes':>6} {'GLB KB':>8} {'Status':>8}")
    print("-" * 78)
    failed = 0
    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        for name, budget in FIXTURES:
            script = fixture_dir / name
            glb = tmp_dir / (script.stem + ".glb")
            obj = tmp_dir / (script.stem + ".obj")
            t0 = time.perf_counter()
            res = subprocess.run(
                [str(marmor), "eval", "--strict", "--scene", "--out", str(glb), "--out", str(obj), str(script)],
                capture_output=True, text=True,
            )
            dt_ms = (time.perf_counter() - t0) * 1000.0
            if res.returncode != 0 or not glb.exists() or not obj.exists() or obj.stat().st_size == 0:
                print(f"{name:<24} {dt_ms:>6.1f}ms {'ERR':>10} {budget:>8} {'-':>6} {'-':>8} {'FAIL':>8}")
                print(res.stdout[-400:], res.stderr[-400:], file=sys.stderr)
                failed += 1
                continue
            tris, nodes, size_b = inspect_glb(glb)
            ok = 0 < tris <= budget
            if not ok:
                failed += 1
            print(f"{name:<24} {dt_ms:>6.1f}ms {tris:>10,} {budget:>8,} {nodes:>6} {size_b/1024:>7.1f} {'PASS' if ok else 'OVER':>8}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
