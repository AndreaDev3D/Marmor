"""Replay two matched surface trim fixtures and measure the exported meshes."""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import statistics
import subprocess
import time


FIXTURES = Path(__file__).with_name("surface-trim")


def load_obj(path):
    vertices = []
    objects = defaultdict(list)
    for line in path.read_text().splitlines():
        words = line.split()
        if not words:
            continue
        if words[0] == "o":
            name = words[1]
        elif words[0] == "v":
            vertices.append(tuple(map(float, words[1:4])))
        elif words[0] == "f":
            indices = [int(word.split("/")[0]) - 1 for word in words[1:]]
            for i in range(1, len(indices) - 1):
                objects[name].append(tuple(vertices[j] for j in (indices[0], indices[i], indices[i + 1])))
    return objects


def host_depth(host, x, z):
    """First +Y hit. Each triangle is intersected in the XZ projection."""
    hits = []
    for a, b, c in host:
        bx, bz = b[0] - a[0], b[2] - a[2]
        cx, cz = c[0] - a[0], c[2] - a[2]
        det = bx * cz - bz * cx
        if abs(det) < 1e-12:
            continue
        dx, dz = x - a[0], z - a[2]
        u = (dx * cz - dz * cx) / det
        v = (bx * dz - bz * dx) / det
        if u >= -1e-9 and v >= -1e-9 and u + v <= 1 + 1e-9:
            hits.append(a[1] + u * (b[1] - a[1]) + v * (c[1] - a[1]))
    return min(hits)


def measure(path):
    objects = load_obj(path)
    host, trim = objects["host"], objects["trim"]
    depths = {}

    def depth(x, z):
        key = (x, z)
        if key not in depths:
            depths[key] = host_depth(host, x, z)
        return depths[key]

    error = 0.0
    for triangle in trim:
        a, b, c = triangle
        for probe in ((a, b), (b, c), (c, a), triangle):
            count = len(probe)
            x = sum(p[0] for p in probe) / count
            z = sum(p[2] for p in probe) / count
            interpolated = sum(depth(p[0], p[2]) for p in probe) / count
            error = max(error, abs(depth(x, z) - interpolated))
    def area(face):
        (ax, _, az), (bx, _, bz), (cx, _, cz) = face
        return abs((bx - ax) * (cz - az) - (bz - az) * (cx - ax)) / 2

    heights = [[depth(x, z) - y for x, y, z in face] for face in trim]
    height = max(max(h) for h in heights)
    lowest = min(min(h) for h in heights)
    # The deviation above only compares points of the host. That the trim itself lies on it shows in
    # the exported heights: the faces at height zero must cover the whole footprint, which is half
    # of the area a closed solid without overhangs shows from the front.
    footprint = sum(map(area, trim)) / 2
    seated = sum(area(f) for f, h in zip(trim, heights) if max(map(abs, h)) < 1e-6)
    return len(trim), error, height, lowest, seated / footprint


def run(exe, args, cwd):
    return subprocess.run([str(exe), *map(str, args)], cwd=cwd, check=True, capture_output=True, text=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream", type=Path, help="pinned upstream executable")
    parser.add_argument("candidate", type=Path, help="executable with surface_trim")
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    for name, budget, tolerance, expected_height in (
        ("bezel", 300, 0.00015, 0.004),
        ("bent", 800, 0.0002, 0.006),
    ):
        for exe, suffix in ((args.upstream, "-upstream"), (args.candidate, "")):
            exe = exe.resolve()
            stem = name + suffix
            source = FIXTURES.resolve() / f"{stem}.marmor"
            obj = out / f"{stem}.obj"
            glb = out / f"{stem}.glb"
            times = []
            for _ in range(5):
                start = time.monotonic()
                result = run(exe, ["eval", "--strict", "--scene", "--out", obj, "--out", glb, source], out)
                times.append(time.monotonic() - start)
            (out / f"{stem}.log").write_text(result.stdout + result.stderr)
            for model in (obj, glb):
                info = run(exe, ["inspect", "--json", model], out).stdout
                (out / f"{model.name}.json").write_text(info)
                invariants = json.loads(info)["invariants"]
                if not (invariants["watertight"] and invariants["consistent_winding"]
                        and not invariants["non_manifold_edges"]):
                    raise ValueError(f"{model.name} did not round-trip as a closed manifold")
            png = out / f"{stem}.png"
            run(exe, ["render", "--scene", "--eye", "0.09,-0.34,0.06", "--look", "0,-0.12,0.01",
                      "--fov", "32", "--size", "768", "--out", png, source], out)
            triangles, error, height, lowest, seated = measure(obj)
            if triangles > budget or abs(height - expected_height) > 1e-6:
                raise ValueError(f"{stem} exceeded {budget} triangles or changed profile height")
            if not suffix and (lowest < -1e-6 or abs(seated - 1) > 1e-3):
                raise ValueError(f"{stem} is not seated: lowest point {lowest}, {seated:.1%} of the footprint on the host")
            if not suffix and error > tolerance + 1e-6:
                raise ValueError(f"{stem} exceeded its probe tolerance")
            print(f"{stem:16} {triangles:4} trim triangles, {error*1000:.4f} mm probe deviation, "
                  f"{height*1000:.3f} mm height, {statistics.median(times)*1000:.1f} ms median "
                  "strict build and two exports", flush=True)


if __name__ == "__main__":
    main()
