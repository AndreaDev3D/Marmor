---
name: marmor-topology
description: Teaches clean mesh topology in Marmor - quads, edge loops, holding edges, cleaning up after booleans, retopology with quad remesh, decimation, LODs and baking detail onto a low mesh, with a measured check for each step. Use when the user asks for good or clean topology, retopo, remesh, quads, edge flow, low poly, fewer triangles, subdivision-ready or animation-ready meshes, or complains about slivers, pinching, bad shading or a messy wireframe.
---

# Marmor: Topology and Retopology

`WT=ok NM=0` says a mesh is closed. It says nothing about topology: a bracket full of needle triangles is watertight too.
This skill covers what the faces should look like for each purpose, how to get there, and how to measure it.

## 1. Decide What the Mesh Is For

| Purpose | Good means | Do | Don't |
|---|---|---|---|
| Rigid game prop, building, vehicle part | Even shading, few triangles, few slivers. Flat n-gons and triangles are fine | Right `segs`, clean, then bevel (section 3) | Quad remesh: an 80 mm bracket went from 1,080 to 6,000 triangles and its surface moved by up to 1.1 mm |
| Subdivision surface (smooth product, car body) | All quads, cells close to square, creases or holding edges | Build from quads (section 4) | Subdivide a boolean result |
| Bends or is animated | Loops around each joint, regular quads between | Rows at the joint (section 5) | Decimate or voxel remesh the bending area |
| Sculpt, scan, SDF or blob turned into an asset | Regular quads, or simply few triangles, plus a normal map | Quad remesh, then bake (sections 6 and 7) | Ship the dense mesh |
| 3D print, `.step`, `.stl` | Closed and accurate | Nothing. Leave it alone | Any remesh: it only moves the surface |

**The script is the best retopology tool.** If the part came from a script, change `segs`, bevel segments or the way it is built and run it again.
Remesh only what has no script: sculpts, scans, imports, SDF and `weld` results.

## 2. Measure It

`features(part)` prints a `topology:` line (MCP: `inspect({part: "plate"})` shows it too):

```marmor
units("mm")
plate = box(80, 50, 8, z0=0) | cut(cyl(7, 40, segs=24))
  | cut(cyl(3, 40, segs=12), at=[(-30,-17,0), (-30,17,0), (30,-17,0), (30,17,0)])
features(plate)
```
```text
topology: quads=76 (90%) tris=0 ngons=8 (up to 28 sides) | drawn as 320 triangles, 128 slivers under 5deg (40%), sharpest 0.0deg | edge min=1.5529 med=1.8274 max=80.0000
```

`poles 3:20 5:8 6+:3` joins the line when at least half the faces are quads and there are no n-gons: 20 inner vertices with 3 edges, 8 with 5, 3 with more.

| In the line | Good value |
|---|---|
| `quads`, `tris`, `ngons` | Subdivision or bending: 100 % quads. Rigid: any, if the n-gons are flat |
| `poles 3: 5:` | Subdivision or bending: together under 10 % of the vertices, none on a joint or in a highlight. Rigid: ignore |
| `poles 6+:` | 0 on a curved, shiny surface: it shows as a star |
| `slivers under 5deg` | Curved or bending surface: aim for 0. Flat faces and hole walls: they do not change the shading, but push the number down |
| `edge min` | Not under 1/1000 of the part. Compare with `med`: far below it means leftovers of a cut |

This plate has 128 slivers among its 320 triangles, all on flat faces. That is fine for a prop and no use for `subsurf`.

- **Where are they?** Tag or group them, on a `_` name so that the check never reaches the export: `_p = body | vgroup("p", sel="poles(4)")` marks every vertex without exactly 4 edges, `tag("nsides>4", "ngons")` the n-gons, `attr("s", 1, domain="edge", sel="length<0.01")` tiny edges. "Matched nothing" is an error that means zero and stops the script, so run these in a copy.
- **100 % quads is not enough.** A voxel mesh is all quads, yet half its vertices were poles on the test blob; the quad remesh of the same blob had 5 %.
- **Look at it:** `--view iso+wire` (MCP `view: "iso+wire"`, also `front+wire`, `quad+wire`) draws the mesh over the picture. `+tris` shows the triangles a game engine draws, `+clay` takes the colours away, `+wire+rig` puts bones and joint axes on top: every joint needs an edge loop on its point and one on each side.
- `.obj` keeps quads and n-gons for other programs. `.glb` and `.stl` always hold triangles.

## 3. Clean Up a Boolean-Heavy Part

Marmor's booleans keep a flat face as a few large n-gons. Lines from a hole to a corner or to the next hole stay: a face cannot hold a hole without one. What makes slivers is too many segments on small holes: each one runs a triangle to a far corner.

| Radius compared with the part | `segs` | Largest gap to the true circle |
|---|---|---|
| Bolt holes, small pins | 12 | 3.4 % of the radius |
| Bosses, pipes | 24 | 0.9 % |
| Large or close to the camera | 32 to 48 | 0.5 to 0.2 % |

On a bracket with seven holes, going from 32 segments everywhere to 24 and 12 halved the triangles (1,100 to 556) and cut slivers from 67 % to 18 %.

Order of operations:

1. All `add` and `cut` calls, with sensible `segs`.
2. `limited_dissolve(angle=1)` joins faces that lie on one plane. **Never leave the angle out on round parts:** the default of 5 degrees merges the facets of any cylinder with more than 72 segments, and a 96-sided one drops to 48.
3. `dissolve_degenerate(d)` with `d` about 1/1000 of the part, if the tiny-edge check finds any. Cuts across a curved, finely divided surface leave them.
4. `bevel`. Always on the clean n-gon mesh: bevelling after `triangulate()` gave 25 % more triangles, worse slivers and twice the vertices in the `.glb`.
5. Leave triangulation to the export. `triangulate()` is for looking and measuring.

```marmor
units("mm")
bracket = box(80, 50, 8, z0=0) | add(box(8, 50, 50, z0=0) | move(-36, 0, 0))
  | add(cyl(12, 10, segs=24, z0=6) | move(16, 0, 0)) | cut(cyl(7, 40, segs=24), at=[(16,0,0)])
  | cut(cyl(3, 40, segs=12), at=[(-22,-17,0), (-22,17,0), (32,-17,0), (32,17,0)])
  | limited_dissolve(angle=1) | bevel(all, 0.6, 2)
```

Flat faces stay flat beside these bevels. Only an imported mesh, whose bevels are shaded round, needs `average_normals(mode="face_area")`.

**Imported triangle soup** (`.stl`, `.glb`): `limited_dissolve(angle=0.5)` brings the flat faces back, and then `bevel` works again. `tris_to_quads()` is the wrong tool here: it left 48 slivers in place on the same file.

```marmor
_soup = box(2, 1, 0.4) | cut(cyl(0.3, 1, segs=24)) | cut(cyl(0.1, 1, segs=12), at=[(0.7,0.2,0), (-0.7,0.2,0)]) | triangulate()
part = _soup | limited_dissolve(angle=0.5) | bevel(all, 0.03, 2)
```

Other tools: `make_planar()` and `split_nonplanar(angle=1)` for bent n-gons after moving vertices; `tris_to_quads()` after a `loft`, which splits every bent quad into triangles; `beautify(angle=1)` flips diagonals on flat areas only.

**Soft joints:** for a pipe on a pipe use `add(b) | fillet(r, "concave", segs=3)` (460 triangles). `add(b, blend=r)` or `weld` gave 9,016 triangles with 1,201 slivers for the same joint. Use those for high models that are baked, or quad remesh afterwards.

## 4. Build From Quads (Subdivision Surfaces)

Four habits: lay out rows yourself, keep cells near square, no n-gon under `subsurf`, and decide for each edge how sharp it stays.

**A hole or wheel arch with loops around it.** Do not cut it. Lay rows from the hole's edge to the outer edge with `sheet`; row 0 is the hole:

```marmor
n = 16
def lim(v, m) = max(-m, min(m, v))
def px(i, j) = -0.36 * cos(pi*i/n) + (lim(-1.25 * cos(pi*i/n), 0.8) + 0.36 * cos(pi*i/n)) * j / 6
def pz(i, j) = 0.36 * sin(pi*i/n) + (min(0.8, 1.25 * sin(pi*i/n)) - 0.36 * sin(pi*i/n)) * j / 6
fender = sheet([[(px(i,j), 0, pz(i,j)) for i in range(n + 1)] for j in range(7)], t=0.02)
  | set_position(offset="(0, -0.1*cos(1.1*x)*sin(1.9*z + 0.35), 0)") | subsurf(1, crease=true)
```

The unsubdivided fender has 236 quads, no triangles and its loops run round the arch. That is 472 triangles; the same panel cut out of a fine grid with a cylinder has 2,192, with slivers at the arch, and a quad remesh of that has 3,040. For a full round hole make the rows closed: `range(n)` and `closed=true`.

**Pockets and panels:** loop cuts first, so that cells are square, then inset and extrude. Without the loop cuts the long thin frame quads fold over each other and `subsurf` refuses the part ("self-intersecting surface").

```marmor
case = box(1.2, 0.6, 0.5) | loop_cut((0,0.3,0.25), cuts=5) | loop_cut((0.6,0.3,0), cuts=2) | loop_cut((0.6,0,0.25), cuts=2)
  | inset("front", 0.07) | extrude("inner", -0.12) | bevel("sharp", 0.02, 1) | subsurf(1)
```

**Round caps:** a cylinder's cap is one n-gon, and subdividing it makes a 16-armed star. Replace it with a grid:

```marmor
knob = cyl(1, 2, segs=16) | bevel("top_rim or bottom_rim", 0.1, 2, profile=1)
  | delete("(top or bottom) and nsides>4") | grid_fill() | subsurf(1)
```

**How sharp an edge stays under `subsurf`:**

| Method | Result on a 2 x 1 x 0.6 box, 2 levels | Use for |
|---|---|---|
| nothing | shrinks to 1.68 x 0.84 x 0.50, an egg | blobs only |
| `subsurf(2, crease=true)` | exact size, knife-sharp, 192 triangles | panel borders, edges that are bevelled later |
| `crease("all", 0.6)` | exact size, edges slightly soft, 192 triangles | cheap soft edges |
| `bevel(all, w, 1)` first | round edge, 1 % smaller, 768 triangles | most products |
| `bevel(all, w, 2, profile=1)` first | tight round edge, flat faces stay flat, 1,728 triangles | close-ups. These are the classic holding edges |

**If a boolean must be subdivided:** `subsurf(crease=true)` refuses faces with holes in them. `triangulate(min_verts=5)` first makes it work, but 28 % of the vertices end up as poles, so keep it to flat areas. On curved ones lay out the rows or quad remesh.
**Bolts, handles, badges:** make them separate parts that sink slightly into the surface. Cutting them in ruins the loops around them.
**Limbs and branches:** `skin(points, edges=, radius=) | subsurf(2)` gives a pipe junction in 416 quads with 4 % poles. Put an extra point on each side of a branch.

## 5. Parts That Bend

A joint needs rows across the bend, close together. Five rows within 0.8 of the radius on either side of the pivot, and wide spacing elsewhere:

```marmor
arm = revolve([(0,-1), (0.2,-1), (0.2,-0.6), (0.2,-0.16), (0.2,-0.08), (0.2,0), (0.2,0.08), (0.2,0.16), (0.2,0.6), (0.2,1), (0,1)], segs=12)
  | armature(bones=[("lower",(0,0,-1),(0,0,0)), ("upper",(0,0,0),(0,0,1),"lower")])
  | pose("upper", (0, 90, 0), preserve_volume=true)
```

Bent by 90 degrees, this keeps 97 % of its volume and a round elbow. One row at the joint keeps 87 % and gives a hard mitre; a decimated arm creases at random places (`game_ready` bends the joints while it simplifies and does better, planned rows do best). Pose it once to test, compare `vol=` with the straight part, then take the `pose` out again.
If `pose` says that the result passes through itself, the rows cross on the inside of the bend: space them wider, or keep the default `weights="auto"`. `weights="heat"` bends more sharply and failed on these rows.
`loop_cut(edge, cuts=n)` adds evenly spaced rows to a part that has none.

A whole character needs planned loops at every joint: write its cage as `polyhedron(points, faces, weights=)` and use the same cage for the game mesh and for the sculpt. Rules and a tested recipe: `marmor-organic`, section 7.

## 6. Retopologise a Dense Mesh

| Input | Use |
|---|---|
| Organic, closed, clean | `remesh(mode="quad", edge_length=e)` |
| Broken, overlapping shells, holes | `remesh(voxel_size=v)` to heal it, then the quad remesh. Voxels chew sharp edges, so not for machined parts |
| Half-machined (sharp edges matter) | `remesh(mode="quad", edge_length=e, preserve_sharp=true)`, with `e` about 0.4 times the smallest hole's radius. Even that moved 3 mm holes by 0.3 mm and cost 11,746 quads |
| Thin shell or plate | Remesh the solid first, then `shell` or `thicken`. A 4 cm wall with 22 cm quads moved by 14 cm |
| Only needs fewer triangles | `decimate` (section 8): closer to the shape for the same count, but no loops |

Steps:

1. **Choose the edge length from the thinnest limb:** at most 0.4 times its thickness. The face count follows: `faces` is about surface area / edge². With longer edges the limb melts away. Marmor then warns `the quads are too large for a feature near (x, y, z), which is gone`, and the result still says `WT=ok`.
2. **Symmetry:** run `symmetrize("x")` first, or the remesh refuses. `symmetry="x"` keeps your `faces` or `edge_length` and gives both halves the same layout.
3. **Compare `size=` and `vol=`** with the original. Changes above 2 % are reported as `remesh() changed the shape: size z 1.650 -> 0.971 (-41%), volume -6%`. A few percent of volume is normal for coarse quads on a round shape; a changed size means something is gone.
4. **Read the log.** The `irregular vertices` should be under 10 % of the faces.

```marmor
_blob = sdf(sphere(1) | scale(1, 0.8, 0.9)) | sdf_union(tube([(0.5,0,-0.5), (0.75,-0.1,-1.3)], r=0.25, cap="round"), blend=0.25)
  | to_mesh(voxel=0.08, threshold=0) | symmetrize("x", side="+")
body = _blob | remesh(mode="quad", edge_length=0.14, symmetry="x")
_bad = _blob | attr("off", expr="dist_to(body)") | attr("bad", 1, sel="attr:off>0.01")
features(body)
```

This turns 2,860 voxel quads into 642 with 5 % poles and no sliver. The `_bad` line reports `bad ... set on 204/2862 points`: 7 % of the old surface lies more than 1 cm off the new one, on a body 2 m wide. `edge_length=0.1` (1,204 quads) brings that to 4 %, 0.23 (234 quads) to 53 %.

| Message or symptom | Meaning | Do |
|---|---|---|
| `triangle pairing (no region is wider than ...)` | Edge too long for the part's narrow faces; the count you asked for is ignored | Shorter edges, or don't remesh |
| `faces=99 was too coarse for a thin feature; remeshed finer` | It used more faces than you asked for | Accept, or remesh the thin part on its own |
| `the quads are too large for a feature near ...` | Even finer quads lost a limb, pin or fin | More faces, or remesh that piece separately and join it again |
| `needs a part that is mirror-symmetric` | Halves differ | `symmetrize("x")` first |
| `kept ... sharp edges` | Creases became loops | Good on machined parts. On a blob, smooth the input |
| Jagged rims | The input was a voxel mesh of a sharp part | Remesh the original solid instead |

**Keep the fine detail in the mesh** (for sculpting on): put levels on the clean cage and pull them onto the original. `multires_level(0)` shows the cage again.

```marmor
_scan = icosphere(1, subdivs=5) | displace(0.12, "marmor_noise", scale=1.5) | displace(0.04, "marmor_noise", scale=9)
sculpt = _scan | remesh(mode="quad", faces=400) | multires(2) | shrinkwrap(_scan)
```

`subsurf(1) | shrinkwrap(original)` does the same for a plain mesh. Neither brings back a limb that the first remesh lost.

## 7. Bake the Detail Onto the Low Mesh

```marmor
high = icosphere(1, subdivs=5) | scale(1, 0.8, 1.2) | displace(0.12, "marmor_noise", scale=1.5) | displace(0.04, "marmor_noise", scale=9)
  | mat("rock", color="#8a8078", roughness=0.8)
low = high | remesh(mode="quad", faces=600) | smooth() | bake(from=high, resolution=512, uv="unwrap")
del("high")
```

- **A remesh leaves the UVs in scraps**: they are carried over face by face, but the new faces do not follow the old islands. The bake notices and makes new ones; `uv="unwrap"` insists on that. Good in the `bake:` line: under about 20 islands covering over 45 %. If the high part wears pictures, the bake carries them over; without a bake they break along the old seams, and a warning says so.
- **Trees, rocks, creatures:** `marmor-organic` has the whole chain from block-out to baked quads.
- **Shade the low mesh smooth**, `smooth()`, on organic shapes. With `flat()` the face borders show as lines.
- **Machined parts:** give the low mesh a one-segment bevel, then `smooth()`, then bake from the version with round bevels. This looked closest to the original at 144 triangles instead of 1,568. `smooth()` without the bevel puts dark gradients on flat faces.
- **`cage=`** is the search distance, measured for you. `texels found no source surface` in the log means it is too short: raise it. If a surface picks up its neighbour, lower it.
- The outline stays that of the low mesh. If it looks angular, add faces there, not texture.

## 8. Fewer Triangles and LODs

| Mode | Good for | Watch |
|---|---|---|
| `decimate(ratio=0.5)` or `decimate(faces=300)` | Anything. Half was invisible on a bevelled bracket (under 0.2 mm on 80 mm) | At a quarter the bevels are gone, at a tenth round holes are triangular notches |
| `decimate(mode="planar", angle=1)` | Flat parts, same as `limited_dissolve` | Large angles eat bevels |
| `decimate(mode="unsubdivide", iterations=2)` | Undoing `subsurf(2)`: gives the exact cage back | Refuses meshes that were never subdivided; bent quads after `subdivide` come back as triangles |

`faces=` is a target count here, not a selection. **To protect a part of the mesh** (a face, a logo, the outline), use a vertex group: weight 0 never collapses, so the rest takes the whole cut. If it stops with "self-intersecting", use a higher ratio: protecting the bracket's boss worked at 0.7, not at 0.5.

```marmor
_top = "z>0.95"
idol = icosphere(1, subdivs=4) | scale(1, 0.8, 1) | add(cyl(0.2, 0.5, segs=24) | move(0, 0, 1.1))
  | vgroup("w", 1) | vgroup("w", 0, sel=_top) | decimate(ratio=0.2, vgroup="w")
```

`game_ready(target_tris=1500, lods=[1.0, 0.5, 0.2])` decimates, bakes and packs every level by itself. Its report line is the check: `silhouette match` of 99 % or more is good for `LOD0`. If the scene already fits `target_tris`, `LOD0` keeps your own layout, split into triangles, so do the clean retopology first and set the target just above its count.

**Lowest level of a scripted part:** build it again instead of decimating. Put the segments in a macro, `def bracket(big, small) = ...`: `bracket(24, 12)` with bevels has 1,632 triangles, without them 528, and `bracket(12, 6)` has 290 with even, six-sided bolt holes. The 300-triangle level that `game_ready` made of the same part had no bevels either, and ragged holes.

## 9. Mistakes That Cost the Most

- Quad remeshing a machined part to "clean" it: more triangles and a surface that has moved. Fix `segs` instead.
- Trusting `WT=ok` after a remesh without reading the warnings and the `changed the shape` note.
- `limited_dissolve()` without an angle on round parts.
- `triangulate()` before `bevel`, `subsurf` or `loop_cut`. Edge loops stop at triangles.
- `subsurf` to hide faceting: use more `segs`, or `smooth()`.
- Judging topology from a shaded picture. Use the `+wire` view and the counts.
