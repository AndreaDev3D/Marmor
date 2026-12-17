# Exact rim of the hole cut through the lofted hull of tests/bevel_general.rs (and
# tests/boolean_warped_crossings.rs), computed in rational arithmetic, independent of the engine.
#
#   python truth.py            reads inputs.txt, writes rim_points.txt
#
# inputs.txt: the hull's 432 points ("h", 9 rings x 48, ring-major, as make_loft builds them) and the
# cylinder's 64 points ("c", after rot(0,90,0)), each coordinate as the hex bits of its f64.
#
# The hull's quads are warped; the kernel cuts them as two triangles split along the shorter
# diagonal (triangulate_face). The cylinder's sides are flat quads. The rim is the intersection of the
# two surfaces, so its points are:
#   - where each of the cylinder's 32 edges (lines along x) pierces a hull triangle (64 points), and
#   - where a hull edge (ring, rung or quad diagonal) crosses a cylinder side (39 points),
# 103 crossings, of which 7 pairs coincide within 1e-9 (cylinder edges at y = +-0.25 or z = +-0.25
# meeting a hull edge), leaving 96 distinct rim points. A crossing of the diagonal a flat cylinder
# side is cut along is no rim point: the side is one plane, its diagonal is not an edge of the
# surface, and the rim runs straight across it.
import os
from fractions import Fraction as Fr
import struct

HERE = os.path.dirname(os.path.abspath(__file__))


def f64(h):
    return struct.unpack(">d", bytes.fromhex(h))[0]


H, C = [], []
for line in open(os.path.join(HERE, "inputs.txt")):
    s = line.split()
    (H if s[0] == "h" else C).append([Fr(f64(x)) for x in s[1:4]])

sub = lambda a, b: [a[k] - b[k] for k in range(3)]
cross = lambda u, w: [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]]
dot = lambda u, w: sum(u[k] * w[k] for k in range(3))
R = lambda s, i: H[s * 48 + i % 48]

tris = []
for s in range(8):
    for i in range(48):
        q = [R(s, i), R(s, i + 1), R(s + 1, i + 1), R(s + 1, i)]
        if dot(sub(q[0], q[2]), sub(q[0], q[2])) > dot(sub(q[1], q[3]), sub(q[1], q[3])):
            tris += [([q[0], q[1], q[3]], ["ring", "diagonal", "rung"]), ([q[1], q[2], q[3]], ["rung", "ring", "diagonal"])]
        else:
            tris += [([q[0], q[1], q[2]], ["ring", "rung", "diagonal"]), ([q[0], q[2], q[3]], ["diagonal", "ring", "rung"])]


def pierce(tri, a, b):
    """Where segment a-b crosses triangle tri (boundary included), or None."""
    n = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]))
    da, db = dot(n, sub(a, tri[0])), dot(n, sub(b, tri[0]))
    if (da > 0) == (db > 0) or da == db:
        return None
    t = da / (da - db)
    p = [a[k] + t * (b[k] - a[k]) for k in range(3)]
    s = [dot(cross(sub(tri[(k + 1) % 3], tri[k]), sub(p, tri[k])), n) for k in range(3)]
    return p if all(x >= 0 for x in s) or all(x <= 0 for x in s) else None


# Cylinder edges: the two points with the same (y, z) (to 1e-12: the rotation leaves 1e-16 noise).
by_yz = {}
for v in C:
    by_yz.setdefault((round(float(v[1]), 12), round(float(v[2]), 12)), []).append(v)
import math
edges = sorted((sorted(p, key=lambda v: v[0]) for p in by_yz.values()), key=lambda e: math.atan2(float(e[0][2]), float(e[0][1])))
assert len(edges) == 32

pts = []
for e in edges:
    for tri, _ in tris:
        p = pierce(tri, e[0], e[1])
        if p:
            pts.append(("corner", p))
hull_edges = {}
for tri, lab in tris:
    for k in range(3):
        hull_edges[tuple(sorted([tuple(tri[k]), tuple(tri[(k + 1) % 3])]))] = lab[k]
for j in range(32):
    e1, e2 = edges[j], edges[(j + 1) % 32]
    side = [e1[0], e2[0], e2[1], e1[1]]
    for (a, b), lab in hull_edges.items():
        for t in ([side[0], side[1], side[2]], [side[0], side[2], side[3]]):
            p = pierce(t, list(a), list(b))
            if p:
                pts.append((lab, p))
                break
uniq = {}
for lab, p in pts:
    uniq.setdefault(tuple(p), lab)
print("crossings", len(uniq))

# Merge points within 1e-9.
items = [([float(x) for x in p], lab) for p, lab in uniq.items()]
groups = []
for p, lab in items:
    for g in groups:
        if sum((p[k] - g[0][0][k]) ** 2 for k in range(3)) < 1e-18:
            g.append((p, lab))
            break
    else:
        groups.append([(p, lab)])
print("distinct rim points", len(groups))
with open(os.path.join(HERE, "rim_points.txt"), "w", newline="\n") as out:
    out.write("# x y z kinds: the exact rim points (truth.py), 17 significant digits\n")
    for g in sorted(groups, key=lambda g: g[0][0]):
        p = g[0][0]
        out.write(f"{p[0]:.17g} {p[1]:.17g} {p[2]:.17g} {'+'.join(sorted({l for _, l in g}))}\n")
