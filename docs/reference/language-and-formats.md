# Language, units, and formats reference

Authoritative specification for Marmor's two modeling dialects, semantic selectors, progressive topic extensions, unit system, and import/export formats (`v0.8.0`). For the exact live compiled prompt text, run `marmor spec` or `npx marmor-3d spec`.

## Coordinate system and evaluation rules

- **Axes**: Right-handed Z-up internally. `glTF` (`.glb`) export automatically converts to Y-up (`[x, z, -y]`).
- **Default unit**: `1.0` equals one meter (`Unit::Meter`) unless overridden by `units("...")`, `--unit`, JS `{ unit }`, or HTTP `unit`.
- **Export target**: The last assigned or modified part exports by default unless a specific `part` or multi-part `scene` export/render (`scene: true` / `--scene` for `.glb`, `.gltf`, `.usdz`, `.usda`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, `.gif`, or `.svg`) is requested.
- **Part origin**: every part carries an origin, Blender's object origin: `(0,0,0)` where it is built, set by a primitive's `at=` / `center=` / `z0=` (several `at=` points: the first), moved with the whole part by `move`, `rot` and `scale` (about the world origin, so `rot` moves the origin's position too), `align`, `align_z0` and `on`. Every other op keeps it: edits, booleans (the first operand's), `join`, `array`, `mirror`, `separate` (every new part keeps it), both dialects, checkpoints, rollback and undo. Simple Deform (`deform("twist"|"bend"|"taper"|"stretch")`), `wave` (its `start=` is measured from the origin), `cast`, `displace` with local texture coordinates, `normal_edit` and `vweight_proximity` (object distance between the origins) work about it, as Blender's modifiers do on a moved object; when one of them uses an origin other than `(0,0,0)` the output says so in a note (`deform: about the part origin (1.0000, 0.0000, 0.0000), ...`). `origin=` / `center=` give another centre. `screw()` and `deform("curve")` use the world origin, axes stay world axes (a part has no rotation or scale of its own), and `pivot()` (the exported local origin) is separate. Example: `box() | array(2, (3,0,0)) | move(0,2,1) | deform("twist")` twists both copies about the first one's centre line, as Blender does.
- **Variables & scope**: Scalar variables persist across stateful `eval` calls (such as MCP sessions) and roll back with `tx`. Mesh variables prefixed with `_` (for example `_tmp = ...`) stay local to the script and do not pollute `scene.parts` or `scene: true` exports. Use `del("name")` to delete a named part from `scene.parts`.
- **Transactional rollback**: Every `eval_script` call pushes an undo snapshot before execution and restores geometry, scalar variables, and `Scene.unit` if any statement fails or violates strict invariants.

## Dialects

| Dialect | CLI `--dialect` values | Structure | Formal grammar |
| --- | --- | --- | --- |
| `Marmor-Pipe` (default) | `pipe`, `marmor-pipe`, `a`, `default` | Expression pipeline: `name = prim \| op \| op` with multi-line `\|`, macros (`def name(p1, p2=default) = expr`, called as `name(a, b)` or `a \| name(b)`), [list comprehensions and conditions](#lists-and-conditions) (`[expr for i in range(n)]`), lists of points joined with `+` (`[(0,0)] + [(cos(pi*i/8), sin(pi*i/8)) for i in range(9)]`), arithmetic (`+ - * / sqrt sin cos tan asin acos atan atan2 abs deg rad pi`), deterministic `random`, `rand`, `noise`, `voronoi` (see [Random numbers and noise](#random-numbers-and-noise)), keyword arguments, and coordinate lists `at=[(x,y,z), ...]`. | `grammar/marmor_pipe.gbnf` (`spec --gbnf`) |
| `Marmor-DSL` (compact) | `compact`, `dsl`, `marmor-dsl`, `b` | Line-oriented imperative statements (`new`, `add`, `sub`, `int`, `bev`, `shl`, `ext`, `ins`, `subdiv`, `mov`, `rot`, `scl`, `z0`, `mir`, `del`, `ckpt`, `rb`, `undo`, `units`). | Built-in EBNF (`spec --dialect compact`) |

## Core `Marmor-Pipe` primitives

| Primitive | Signature | Notes |
| --- | --- | --- |
| `box` | `box(sx=2, sy=sx, sz=sy, at=, z0=, calc_uvs=true)` | Centered at origin unless `at` or `z0` is given. Defaults, vertex order, face order and UVs are Blender's Cube. Every primitive here (and `plane`, `grid`, `circle`) carries Blender's Generate UVs map unless `calc_uvs=false`. `tube`, `sweep`, `ribbon`, `text3d`, `extrude2d` and `revolve` carry the map Blender gives the converted curve, text or Screw. `loft` carries U round the section and V along the sections. All of these take `calc_uvs=false`; their cap faces map to a line (Blender's rule), so use `unwrap()` or a projection to texture them. |
| `cyl` | `cyl(r=1, h=2, segs=32, axis=z, fill="ngon", at=, z0=)` | Blender's Cylinder: the first vertex is on +Y and the ring runs clockwise seen from +Z (`segs=6`: vertices at `90 - k * 60` degrees; before 2026-12-12 the first vertex was on +X), Blender's vertex and face order and UVs. `fill` is Blender's Cap Fill Type: `"ngon"` (one face per cap), `"fan"` (triangles around a centre vertex) or `"none"` (no caps: an open tube). |
| `cone` | `cone(r0=1, r1=0, h=2, segs=32, fill="ngon")` | Tapered frustum or cone when `r1=0`; `fill` as for `cyl`. Same vertices, order and UVs as Blender's Cone. |
| `sphere` | `sphere(r=1, segs=32, rings=16)` | Closed watertight UV sphere: `segs` around, `rings` from pole to pole; the defaults, positions and UVs are Blender's UV Sphere (rings stay 16 whatever `segs` is, as in Blender). |
| `icosphere` | `icosphere(r=1, subdivs=2)` | Geodesic triangle sphere numbered like Blender's Ico Sphere: `subdivs=1` is the icosahedron (20 faces), each level splits every triangle in four (`20 * 4^(subdivs-1)` faces, clamped to `1..=7`). Alias `ico_sphere`. |
| `torus` | `torus(R=1, r=0.25, segs=48, rings=12)` | Major radius `R`, minor tube radius `r`; `segs` around the major circle, `rings` around the tube: Blender's default torus, vertex order and UVs. `torus(exterior=, interior=)` gives the outer and inner radius of the ring instead (Blender's Exterior/Interior dimensions). |
| `revolve` | `revolve([(r, z), ...], segs=32, angle=360)` | Lathe profile around Z; auto-closes to `r = 0` unless the first and last points coincide (an off-axis closed loop). `0 < \|angle\| < 360` makes a partial turn from `+X` (counter-clockwise from `+Z`, clockwise when negative) closed by two flat faces tagged `end`; `segs` counts segments per full turn, so the arc uses `ceil(segs * \|angle\| / 360)` steps. The closed profile must not cross itself. |
| `arc_tube` | `arc_tube(center=(x, y, z), rx=, rz=, start=-90, end=90, r=0.08)` | Swept tube along an XZ elliptical arc (degrees). |
| `tube` | `tube([(x, y, z), ...], r=0.08)` | Circular tube along a 3D polyline or `bezier()`/`nurbs()` path. |
| `extrude2d` | `extrude2d([(x, y), ...], z0, z1, holes=)` | Watertight 2D polygon extrusion with optional inner hole loops. |
| `pipe` | `pipe(ro, ri, h)` | Hollow cylinder (outer radius `ro`, inner radius `ri`). |
| `gear` | `gear(teeth, module=1.0, h=1.0, pressure_angle=20, bore=0)` | Involute spur gear (tooth 0 on `+X`; meshing pair at center distance `m*(z1+z2)/2` with gear 2 rotated `180/z2` degrees when `z2` is even, `0` degrees when `z2` is odd). |
| `loft` | `loft([(z, [(x, y), ...]), ...], segs=, exact=)` | Lofted solid between planar cross-sections at heights `z`. Sections with the same number of points keep their own points (`exact=true`, the default then); `segs=n`, a wall `t=` or sections with different counts resample every section to `n` points (24 by default; `exact=false` forces it). |
| `thread` | `thread(r0, r1, pitch, turns)` | Helical screw thread solid (`r0`/`r_minor`, `r1`/`r_major`). |
| `sweep` | `sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)` | Parallel-transport 3D rail sweep with optional taper and twist. The profile's y points up and its x to the right of travel (on a path along +X, y goes to +Z and x to -Y), as Blender maps a bevel object. |
| `text3d` | `text3d("TEXT", height=0.5, depth=0.1)` | Watertight 3D extruded vector text (`size=` alias supported). |

## Core `Marmor-Pipe` operators and queries

| Category | Operators |
| --- | --- |
| Booleans | `add(b, at=)`, `cut(b, at=)`, `intersect(b)` (`at` accepts `(x,y,z)` or `[(x,y,z), ...]`). `add` and `cut` also take a list of parts: `add([a, b, c])`, `cut([hole(x) for x in xs])`; any other op takes a list as the one part that its parts make together: `feet = [box(...) for x in xs] \| bevel(sharp, 0.01) \| steel`; a part of the list that only fits once its neighbours are there waits for them, and an error names the item. Parts that lie flush on each other join without any overlap; a gap of up to 1/50,000 of the extent of both parts counts as a rounding error, and `add` closes it. Parts that meet only along an edge or at a corner are not one closed solid and stay refused. The result keeps the operands' polygons: untouched faces come back with the same vertex loop, cut faces as one polygon per flat piece; a face around a hole is split by cuts from corner to corner, chosen by length alone (equal lengths taken together), so a symmetric part gets a symmetric layout whatever the order, numbering or orientation of its input (a slot across a block's top: four quads). One `cut` with the tools joined (`cut(a | add(b))`, or `at=[...]` with any number of tools, whose passes of four are laid out together after the last) is laid out as a whole; `cut(a) | cut(b)` keeps the edges the first cut made, as Blender's booleans do. Loop tools work on the result; the same goes for every operation built on a boolean (mirror with union, array with merge, inward extrude, bisect, groove, ...). Materials follow Blender's default, `material_mode="index"`: the tool's faces take the part's material at the same slot, so `a | mat("red") | add(b | mat("blue"))` comes out all red; `material_mode="transfer"` keeps each operand's own material (a two-colour print, a painted inlay). |
| Patterns and symmetry | `mirror(x\|y\|z)`, `array(n, step)` / `pattern_linear(n, step)`, `radial(n, r=, axis=z)` / `pattern_radial(n, r=, axis=z)`, `symmetrize(axis)`, `merge(distance)` / `merge_by_distance(d)`; options in [Generate modifiers](#generate-modifiers) |
| Topology modifiers | `shell(t=0.01, open_top=true)`, `subsurf(levels=1, crease=false, limit_surface=true, type="catmull_clark", boundary="all", use_creases=true)` (Blender's Subdivision Surface with its default Use Limit Surface: every vertex sits on the Catmull-Clark limit surface, the same positions as Blender; `limit_surface=false` keeps the subdivided cage's own positions, which lie inside the limit surface — before this default changed, `box(2,2,2) | subsurf(2)` had volume 2.796, now 2.453 as in Blender; `crease=true` makes every edge whose faces meet at 55 degrees or more fully sharp, `crease=<degrees>` sets that angle; the angle is measured once on the input and the marked edges stay sharp at every level, exactly like Blender's edge crease 1 on them (`crease=30` gives the same vertices as `crease("sharp:30", 1) | subsurf(n)`); `type="simple"` is Blender's Simple subdivision (triangles into three quads, no smoothing); `boundary="keep_corners"` keeps open-boundary corners in place; `use_creases=false` ignores crease weights; `quality=3` is Blender's Quality: semi-sharp creases are refined up to that many levels from the base mesh and the sharpness left is then ignored, as in Blender (raise it for the exact semi-sharp limit); `uv_smooth="keep_boundaries"` is Blender's UV Smooth (`none` interpolates UVs linearly, `keep_corners`, `keep_corners_junctions`, `keep_corners_junctions_concave`, `all` smooths island boundaries too); custom normals are dropped as in Blender unless `use_custom_normals=true`), `bevel(edges="all", w=0.1, segs=1, profile=0.5, mode="offset", angle=30, clamp=true, affect="edges")`, `fillet(r=0.1, edges=sharp, segs=6)`, `extrude(faces, d, mode="normals", dir=)`, `inset(faces, amt, depth=0, individual=false, outset=false)` (see [Bevel and fillet](#bevel-and-fillet) and [Extrude and inset](#extrude-and-inset)) |
| Transforms and placement | `move(x, y, z)`, `rot(rx, ry, rz)`, `scale(sx, sy, sz)`, `align(x\|y\|z, min\|center\|max, val)`, `on(base, gap=0)`, `align_z0(z)` |
| Materials | A material is defined once and used by its name, as in Blender: after `mat("steel", color=(0.4, 0.4, 0.42), metallic=0.9)` on one part, `mat("steel")` puts the same material on the next, so a new colour is one edit. `steel = mat("steel", color=...)` on a line of its own defines it without a part, for `part \| steel`. `mat(name, color=(r, g, b[, a]), metallic=0.0, roughness=0.5, alpha=1.0, emissive=(r, g, b), emissive_strength=1.0, transmission=0.0, ior=1.5, double_sided=false, faces=)`, `color(r, g, b[, a], alpha=)` (display sRGB converted to linear RGB in glTF `.glb` export; a colour is also written `"#RRGGBB"` or `"#RRGGBBAA"`). Images: [Image textures](#image-textures). |
| Queries, state, and units | `clearance(a, b)` (the smallest distance, `CONTACT` for parts that touch, `INTERSECTING` with the depth for parts that share room; `clearance("wing_*", "hull")` measures many pairs, see [below](#clearances-of-many-parts)), `touching("mount_*", "hull")`, `section(part, z)`, `units("m\|cm\|mm\|um\|in\|ft")`, `checkpoint(tag)`, `rollback(tag)`, `undo()`, `del(name)` |

### Clearances of many parts

```text
hull = box(4, 1, 1)
frame = box(2, 1, 0.1, at=(0, 0, -1.55))
wing_L = box(1, 2, 0.1, at=(0, -1.5, 0.2))
wing_R = box(1, 2, 0.1, at=(0, 1.6, 0.2))
leg_L = box(0.1, 0.1, 0.9, at=(-0.8, 0, -1.05))
leg_R = box(0.1, 0.1, 0.9, at=(0.8, 0, -1.05))
mount_1 = box(0.2, 0.2, 0.2, at=(0, 0, 0.55))

clearance("wing_*", "hull")              # every wing against the hull
clearance(["leg_L", "leg_R"], "frame")   # a list of names, or of parts
clearance("leg_*")                       # each against each
touching("mount_*", "hull", depth=0.1)   # these are meant to sink in

door = box(0.6, 0.04, 0.8, at=(1, -0.53, 0)) | joint("hull", "revolute", axis="z", limits=(-100, 0), pivot=(0.7, -0.53, 0))
clearance_sweep("door", "wing_*")        # how near the open door comes to a wing, and at which angle
```

- Names stand in quotes, and `*` stands for any letters. Several pairs give one table: overlaps first, the deepest on top, then pairs that touch, then the gaps, the smallest on top. The value is the smallest distance, 0 when parts touch or overlap.
- The depth of an overlap is how far the deepest point of one part lies under the surface of the other, to about 5 %.
- `clearance_sweep(part, others="*", steps=12)` turns or slides a jointed part through the `limits` of its joint, together with everything that hangs on it (no other joint moves, and its parent stays as it is modelled), and measures it against the other parts by the same rules. There is one line for each of them: the nearest approach and the angle (or the way in model units) where it is, or every stretch on which they touch or overlap, with the greatest depth. Between two steps the nearest approach and the ends of a stretch are looked for more closely; a thin part that passes between two steps needs more of them. A turning joint without limits, or with more than a turn between them, makes one full turn. The value is the smallest distance.
- The lint names pieces that touch nothing though they belong to a larger object, with the move that seats them: `FLOATING_PART: ball: touches nothing; post is nearest, 0.0600 away: move(0.0000, 0.0000, -0.0600) brings them together`. Every build of a whole scene (`--scene`, MCP `eval`) looks for them. Loose pieces inside one part and `inst()` copies count each for itself. Left out: a gap below 2 % of the piece's own size, what something holds from two opposite sides (a pin in its bore, a chain link), what stands on the ground at z = 0, what is half as large as the largest object or further away than a quarter of its size, and parts with a `joint` or a parent.
- `touching(a, b="*", depth=)` tells the lint (`--critique`, `marmor lint`) that parts overlap on purpose, like brackets sunk into a hull. They are counted instead of reported. With `depth=`, an overlap deeper than that is still reported.
- `intersect` stops the script when two parts have nothing in common. To ask whether they do, use `clearance`.

## Semantic selectors

| Selector kind | Built-in selectors |
| --- | --- |
| Edge selectors (`bevel`, `fillet`) | `vertical`, `horizontal`, `top_rim`, `bottom_rim`, `outer_rim`, `sharp`, `sharp:<deg>`, `convex[:<deg>]`, `concave[:<deg>]`, `boundary`, `all`, and coordinate tests on the edge midpoint: `x>N`, `y<N`, `z>N` … |
| Face selectors (`extrude`, `inset`) | `top`, `bottom`, `front`, `back`, `left`, `right`, `sides`, `all`, `max_z` … `min_y`, `tag:<name>` (or a bare tag name), coordinate tests on the face centroid (`x>N`, `z<N` …), and `normal:(x,y,z)[:tol_deg]` or `normal:+x[:tol_deg]` (faces whose normal is within `tol_deg`, default 10, of the direction) |
| `mat(faces=)`, `color(faces=)` | Any face selector expression (`faces="top and x>0"`, `faces="tag:cap or tag:rim"`, `faces="normal:+x"`). A string that is exactly a tag on the part means that tag, as before (so `faces="top"` on a box after a cut still takes only the faces tagged `top`); `tag="name"` is always a tag. A selection that matches no face gives a warning. |

Selectors are strings: a coordinate test or a combination written without quotes (`delete(z > 5)`, `delete(top or bottom)`) is an error that shows the quoted form (`delete("z > 5")`). `and`, `or` and `not` combine selectors inside one quoted string only.

### Extended selectors (faces, edges and vertices)

These work in every face and edge argument and in `verts=`, and combine with the words above. A function evaluates on the element kind it is used for (faces, edges or vertices); regions test the element's centre (face centroid, edge midpoint, vertex position).

| Selector | Selects |
| --- | --- |
| `in_box((x0,y0,z0), (x1,y1,z1))`, `in_sphere((x,y,z), r)`, `in_cyl((x,y,z), r)`, `in_cyl(p0, p1, r)`, `in_poly((x,y), (x,y), ...)` | Elements inside a box, sphere, infinite Z cylinder (circle select from the top) or finite cylinder from `p0` to `p1`, or inside a polygon seen from the top (lasso). |
| `nearest((x,y,z))` | The one element closest to the point (true distance to the face or edge). |
| `grow(sel, n=1, face_step=true)`, `shrink(sel, n=1, face_step=true)` | Blender's Select More / Less, `n` times. Faces: neighbours sharing a vertex (`face_step=false`: sharing an edge). Vertices and edges: by default the elements of the faces around the selection (Face Step); `face_step=false` steps along edges. `shrink` drops the elements that border unselected ones the same way. |
| `linked(seed)`, `linked(seed, delimit)` | The connected shell holding the seed, a point `(x,y,z)` or a selector (vertex and edge seeds start from the faces around them, as Blender). `delimit` stops the walk at: an angle in degrees (faces differing by more: linked flat faces), `"seam"`, `"sharp"` (marked edges), `"normal"` (faces of opposite winding), `"uv"` (UV seams), `"mat"` (material changes); join several with `+`: `"seam+mat"`, `"30+mat"`. Blender's operator remembers Seam; Marmor has no default delimit. |
| `loop(seed, delimit=)`, `ring(seed, delimit=)` | The edge loop or edge ring through the seed edge (a point picks the nearest edge, or an edge selector), walked by Blender's rules: through four-edge vertices; round the rim of an n-gon (5+ sides) through three-edge vertices when the seed edge borders one (cylinder caps, stopping where the rim meets another edge); along open edges on a surface border, stopping at corners. Rings cross quads. As faces, `ring` is the face loop and `loop` the faces along the edge loop. Triangulated regions (`knife` or `imprint` results) have no loops; boolean results keep the operands' quads. `delimit="seam"` or `"sharp"` (ring also `"mat"`) stops at marked edges as Blender 5.1: a loop started on a mark follows the marks, otherwise it stops at a vertex touching one; a ring includes the delimiting edge and stops. `delimit=` is Blender's whole Delimit set, joined with `+`: loops also `"outer_corners"` (stop at a two-edge corner of an open border), `"inner_corners"` (stop at a border vertex with more than three edges), `"ngons"` (stay on, or off, an n-gon's free rim); rings `"ngons"` (quads only; without it a ring crosses even-sided n-gons to the opposite edge); `"none"` for no switch. Unset is Blender's default: `"outer_corners+ngons"` for loops, `"ngons"` for rings; a set given replaces it, as in Blender. |
| `boundary(faces)` | The outline edges of a face region (as vertices: their ends; as faces: the region faces on the outline). Bare `boundary` still means open edges. |
| `similar_region(faces)` | Blender's Select Similar Region: the faces plus every region elsewhere on the part whose topology matches one of their connected groups (faces meeting at a vertex form a group), found by Blender's matching walk. With fewer than two faces nothing is added (Blender reports "No face regions selected"). |
| `region(edges, bigger=false)` | Faces enclosed by the edges: of the pieces the edges border, every piece except the largest (by face count, then area), for example `region(loop((0,0,1)))`; `bigger=true` gives the largest piece instead (Blender's Select Bigger). Edges that separate nothing give the whole connected piece, as Blender's Loop Inner-Region does. |
| `nth(sel, n, offset=0, keep=1, start=(x,y,z))`, `checker(sel, offset=0, start=)` | Blender's Checker Deselect: elements are numbered by steps from the start element (faces across edges, edges and vertices through vertices; a closed loop is walked one way round); in each run of `n`, the last `keep` stay: kept when `(offset + steps) % n >= n - keep`. The start is the selected element nearest `start=` (Blender's active element), else each piece's element lowest in x, then y, then z; the start itself is dropped when `offset=0`. `checker` = `nth(sel, 2)` (Blender skip 1, nth 1); Blender's spelling `nth(sel, skip=1, nth=1, offset=0)` means `n = skip + nth`, `keep = nth`. |
| `random(sel, ratio, seed=0)` | Blender's Select Random: exactly `floor(count × ratio)` elements of the selection (computed in single precision, as Blender does), picked by a seeded shuffle; the same seed picks the same elements on the same geometry. Which elements differ from Blender (different random generator). |
| `similar(seed, mode, tol, compare="equal")` | Blender's Select Similar. Faces: `normal`, `coplanar` (degrees, default 1), `area`, `perim` (absolute difference, default 0), `sides`, `mat`. Edges: `length`, `dir` (degrees, either sense), `faces` (number of faces), `face_angle` (degrees between the two faces; default 1), `crease`, `bevel` (edge weights), `seam`, `sharp` (same mark state). Vertices: `normal`, `faces`, `valence` (Connecting Edges), `groups` (number of vertex groups with weight > 0), `crease`. `compare="greater"` / `"less"` keep values at least the smallest seed value (minus `tol`) / at most the largest (plus `tol`); for whole numbers strictly greater / less (not for normal, dir, coplanar, face_angle, mat, seam, sharp, groups). The seeds always stay selected. Blender's edge `length` compares squared lengths; Marmor compares lengths. |
| `mirrored(sel, "x"\|"y"\|"z"\|"xy"\|..., extend=false)` | The mirror image of the selection across the planes through the origin, one axis after another (Blender's axis set); `extend=true` keeps the original too. |
| `side_of((x,y,z), axis, sign="pos", tol=0.0001)` | Blender's Side of Active: vertices on the `"pos"` or `"neg"` side of the point along `"x"`, `"y"`, `"z"` or a direction `(dx,dy,dz)` (Blender's Normal, View or custom orientation) (level counts as either), or `"align"`ed with it within `tol`; edges and faces whose vertices all are. The level is the point given; Blender's is its active vertex, so give a vertex position to match it. |
| `interior`, `loose`, `ungrouped` | Faces whose every edge has more than two faces; loose geometry (vertices in no face, faces sharing no edge with another face); vertices with zero weight in every vertex group. Valid solids have no interior or loose elements. |
| `path(p0, p1, topology=false, fill=false, face_step=false)` | Blender's Shortest Path between the elements nearest the two points: as edges or vertices, the vertex path by length (`topology=true`: by edge count); as faces, the face path across edges (`face_step=true`: across corners too). `fill=true` is Fill Region: every element on any shortest path by count. When several paths are equally short, the one chosen can differ from Blender's. Mark it with `seam(path(...))`, `mark_sharp(...)`, `crease(...)`, `bevel_weight(...)`. |
| `non_manifold`, `non_manifold(boundary=, multi_face=, non_contiguous=, verts=)` | Blender's Select Non Manifold, all flags on by default: edges on one face (open boundary), on three or more, between faces of opposite winding (non-contiguous), and vertices that are not manifold (bow ties); as vertices: those and the ends of the edges; as faces: faces whose edges all are flagged (none on an open grid). Empty on a valid solid. |
| `nsides=4`, `area>0.5`, `perim<2`, `length>0.3`, `valence=3` | Comparisons (`=`, `!=`, `>`, `<`, `>=`, `<=`) on face corners, area and perimeter, edge length, edges at a vertex. |
| `poles(n=4, "notequal"\|"equal"\|"greater"\|"less", exclude_nonmanifold=true)` | Blender's Select by Pole Count: vertices by number of edges (default: every vertex not on four edges), leaving out vertices on open or multi-face edges. |
| `mat:name` | Faces with that material (`mat:default` for unassigned faces). |
| `tag:name` | Faces carrying the tag; on edges and vertices, the parts of those faces. |
| `faces(sel)`, `edges(sel)`, `verts(sel)` | Convert from another kind: to smaller elements every part is kept, to larger elements only those whose vertices (or edges) are all selected. |
| `normal:(x,y,z)[:tol]`, `dir:(x,y,z)[:tol]` | On edges and vertices, the edge's average face normal or the vertex normal; `dir` is the edge direction (either sense). `tol` is an angle in degrees (default 10): `normal:-z:20`. |

Every named parameter can also be given by keyword, inside a selector string or in the script: `random(all, 0.5, seed=1)`, `nth(top, n=3, start=(-1,-1,1))`, `similar(seed, "area", tol=0.01)`, `grow(top, steps=2)`; an unknown name is an error that lists the parameters. Called unquoted in the script, these functions accept variables and expressions and return the selector text: `transform(in_sphere((x, 0, h), r), move=(0, 0, 0.1))`; mode words are then quoted strings (`similar(seed, "area")`, `side_of(p, "x", "neg")`); an unquoted mode is an error that says so. `+` joins selector strings and numbers: `extrude("z>" + h, 0.1)`, `in_box(a, b) + " and top"`. A `def` macro with the same name takes precedence.

`tag(sel, "name")` adds a user tag to the selected faces so the selection can be reused as `tag:name` after later edits (tags follow faces through every operation). Operations tag the faces they create: `extrude` → `cap`, `wall`; `inset` → `inner`, `rim` (for `inset` and `extrude` these mark only the latest call's faces; each call's own faces also carry `<name>_inner`, `<name>_rim`, `<name>_cap`, `<name>_wall`, named by `tag=`, by the selector's tag, or `inset1`, `extrude2` ... in call order; the selector tags `panel` and `score` count as generic, so `inset("tag:panel", ...)` numbers its faces `inset1_rim` ...); `imprint` without `tag=` → `panel` on every untagged panel and `panel1`, `panel2` ... on each call's own faces (open lines keep `score` only); `bevel` → `bevel`, `bevel_corner` (with `tag="x"` also `x`, `x_corner`, `x_cap`); `fillet` → `fillet`; `cut` → `bool:cut` (the faces taken from the tool); `intersect` → `bool:intersect`; `bisect` → `bisect_cap`; primitives tag their faces (`top`, `bottom`, `side`, `front` … `surface`, `cap`, `end`).

Selectors combine inside one quoted string with `and`, `or`, `not` and parentheses; `not` binds tightest, then `and`, then `or`. Spaces around `<` and `>` are allowed. Examples: `fillet(0.1, edges="sharp and not vertical")`, `extrude("top and z>0.4", 0.2)`, `bevel("vertical and (x>0 or y>0)", 0.05)`, `inset("not (top or bottom)", 0.05)`. Bare (unquoted) single selectors work where they are plain words: `edges=sharp`, `edges=convex`, `edges=concave`, `extrude(top, 0.2)`.

## Bevel and fillet

`bevel(edges="all", w=0.1, segs=1, profile=0.5, mode="offset", angle=, clamp=true, affect="edges")` works on any manifold edge selection of a closed solid: straight edges, curved chains made of many short edges (boolean intersection curves, loft rims), convex and concave edges, chains that run into a corner where three or more bevelled edges meet (the corner becomes a round patch, spherical on a box corner), and chains that stop at a vertex (the profile runs out into the end faces). The requested `segs` (1 to 64) is always produced, or the call fails with the reason. With no arguments it is Blender's Bevel modifier as added: `bevel()` bevels every edge sharper than 30 degrees, 0.1 wide, in one segment; a number first is the width (`bevel(0.2)`, `bevel(0.2, 3)`).

- `profile`: 0.5 is round (a circular arc where the faces meet at a right angle; elsewhere, as in Blender, the quarter circle stretched onto the band's frame, an elliptic arc; `fillet` keeps true circles), 0.25 a straight chamfer, values towards 1 bulge to a square corner, towards 0 a cove (Blender's superellipse profile).
- Custom profile (Blender's Profile Type: Custom): `profile=` also takes a preset, `"line"`, `"support_loops"`, `"cornice"`, `"crown_molding"` (or `"crown"`) or `"steps"` (Blender's Line, Support Loops, Cornice Molding, Crown Molding and Steps; Blender's own names such as `"Cornice Molding"` work too), or the points of a profile of your own in the coordinates of Blender's profile widget, from `(1, 0)` (the band's start) to `(0, 1)` (its end), `(1, 1)` being the unbevelled edge and `(0, 0)` the corner opposite it: `profile=[(1, 0), (0.9, 0.35), (0.55, 0.45, "vector"), (0.3, 0.8), (0, 1)]`. A point's third item is its handle type, `"auto"` (default), `"vector"` (a sharp corner), `"free"` or `"aligned"`, or a pair for its two sides (`("auto", "vector")`); a free or aligned point takes its two handle positions after that, `(0.9, 0.35, "free", (0.95, 0.2), (0.8, 0.5))`. The profile is sampled as Blender samples it: a Bezier path, segment points on its sharp corners first and then on its most curved stretches, Support Loops and Steps built for the bevel's `segs`; `profile_sampling="curves"` (default), `"straight"` (Sample Straight Edges) or `"even"` (Sample Even Lengths). On a chain of edges every profile runs the same way round, as Blender orders them (each chain starts on its first edge's lower side); a vertex bevel runs every profile from its end. `custom_profile=` takes the same values and leaves `profile=` its number, which shapes the arc miters (as Blender's Shape value does with a custom profile). A custom profile needs a width mode (not `mode="radius"`). Two deliberate differences from Blender: where samples meet (Support Loops repeats one, Steps can run back onto a corner) Blender keeps two vertices joined by faces of no area, Marmor welds them; and where Blender's corner grid folds or crosses itself (a corner patch at 6 segments, an L-shaped block's inner corner) Marmor uses its relaxed fill, as with the round profiles. Measured against Blender 5.1 on a cube, an L-shaped block and a cylinder rim, every preset and a hand-made profile at 2 to 8 segments and the three sampling modes: the same vertices (within 1e-6) and faces.
- `mode`: `offset` (distance from the edge to the bevel boundary along each face), `width` (width of the chamfer face), `depth` (distance from the edge to the chamfer face), `percent` (percent of the neighbouring edge length), `absolute` (distance along the neighbouring edges). With `percent` and `absolute` each new edge runs through the points that far along the face's edges beside the bevelled one at both ends, so on a face whose sides are not square to the edge the band tapers, as in Blender.
- `angle`: only edges whose faces bend more than this many degrees are bevelled (Blender "Limit Method: Angle"); `angle=0` bevels every selected edge. The default is 30 with the broad selectors `all`, `sharp`, `convex`, `concave` (alone or combined with `and` / `or`) and 0 with an explicit selection (`vertical`, `top_rim`, `boundary(tag:p1)`, `z>0.4`, ...), which is bevelled whole as Blender's Bevel tool does. An edge exactly at the angle stays sharp, as in Blender's modifier (it bevels where the face normals' dot product is under cos(angle + 0.000000175): a 12-sided prism's sides, at 30 degrees, stay sharp under the default). Inside `bevel` a bare `sharp`, `convex` or `concave` takes the bevel's angle instead of the selector's own 35 degrees (`convex` at the default = Blender's convex edges over 30 degrees); with a number (`convex:40`) or combined with other selectors it keeps the selector's own angle as well. Skipped edges of a selection are reported in a warning.
- `clamp=true` (default) keeps the full width where it fits; where it does not (overlapping bevels, an edge too short) it narrows the whole selection to Blender's limit (`bevel_limit_offset`, one width, as Blender's Clamp Overlap), narrower only where Marmor's own checks refuse, and warns; a width that fits only below 5% of itself is an error that says why, naming the stage that failed (a failure that persists at 5% comes from the shape there, not the width). A chain along an earlier bevel's band that does not fit at the width is left sharp, and the warning names the chain and why. `clamp="blender"` always narrows to Blender's limit, as Blender's Bevel modifier does with Clamp Overlap: that limit also reacts to flat edges inside a face's plane (a boolean's split of a coplanar face), so it can narrow a bevel that fits, down to nothing where such a face has vertices in line (Blender's single-precision angles, reproduced). `clamp=false` refuses and names the largest width that fits.
- `corner_rule="blender"` (default) or `"inside"`: which corners of three bevelled edges take the cube-corner patch. `"blender"` is Blender's test (the offsets agree on one side), so beside a loop-slid corner the profiles can leave the part a little and a part and its mirror image bevel differently, as in Blender; `"inside"` requires both sides, so those corners take the general patch, stay inside the part and mirror with the input; it also evens the loop-slid offsets round a loop with one unslid corner without depending on the direction the loop is walked (Blender's evening does, so a part and its mirror image can bevel apart there, as the dispenser's side plates by 1.05).
- `affect="vertices"` bevels the vertices of the selected edges instead (corner cuts; round corners with `segs>1`).
- New faces are tagged `bevel` (strips), `bevel_corner` (corner patches) and `bevel_cap` (chain ends) for later selection.
- `harden_normals` (default `true` on a smooth-shaded part, i.e. unless `flat()` was applied, and not on a part carrying custom normals of its own, e.g. from `point_normals`): custom normals so the faces beside the band keep their own normal up to its border and the band turns from one to the next (Blender's Harden Normals). **Deliberate difference from Blender**, whose default is off: without it, auto-smooth blends the flat faces with the band and they show dark gradients. `harden_normals=false` gives Blender's default shading. `mark_sharp=true` marks the band's borders sharp. The same two options apply to `fillet`.
- `mark_seam=true`: a seam on a bevelled edge moves to the two borders of its band (Blender's Mark Seams); without it the seam goes with the edge.
- `loop_slide=true` (Blender's Loop Slide, the default): where one unbevelled edge runs between two bevelled ones (the side edges below a bevelled top loop), the band's corner slides along that edge, and the offsets along each such loop are evened out so the band keeps its width; `loop_slide=false` puts the corner where the two offset lines meet, dropped onto a face, as Blender.
- `vmesh="grid"` (default) or `"cutoff"`: Blender's Vertex Mesh. With `cutoff`, at a vertex where three or more bevelled edges meet each profile is closed by a flat face down to two corner points (below its ends, on the line where the neighbouring profiles' planes meet), and one face through those points closes the vertex (none at a cube corner, where they coincide). Where the profiles' planes meet so steeply that Blender's cutoff faces cross themselves (the base corners of a frustum or pyramid), the grid fill stays.
- `miter_outer="sharp"` (default), `"patch"` or `"arc"`, `miter_inner="sharp"` (default) or `"arc"`, `spread=0.1`: Blender's Outer / Inner Miter and Spread. Where two bevelled edges meet at a reflex angle in a face (an L-shaped block's inner corner), `sharp` meets their offset lines in one point; `patch` adds a flat patch and `arc` a round one there, shaped by the `profile` value as Blender's (the outer miter at a vertex of three or more bevelled edges); an inner `arc` (angles under 180 degrees) rounds the corner and moves its ends `spread` out along the two edges. Ignored with `vmesh="cutoff"`, as Blender. Where Blender's own miter patch folds (an inner arc at a concave corner with three or more segments, or with a spread), the bevel is refused with the reason.
- `material=`: the new faces' material, a slot index of the part (`material=1`) or the name of one of its materials (`material="brass"`); `-1` (the default) gives them the material of the faces beside them.
- `face_strength="none"|"new"|"affected"|"all"` (Blender's Face Strength, read by `weighted_normal(face_influence=true)`): `new` makes the corner patches weak and the bands medium, `affected` also the faces the bevel rebuilt strong, `all` every other face too. Faces it does not set keep the strength they had.

`fillet(r=0.1, edges=sharp, segs=6)` is a rolling-ball fillet of radius `r` (0.1, the Bevel modifier's width, when not given): exact cylinders on straight edge runs with mitred joints, ball-like corners and weld beads on concave edges; curved or finely tessellated chains fall back to the bevel core in radius mode. In short, `bevel` measures a width along the faces, `fillet` a ball radius. On a joint such as a pipe tee, where the seam flattens out near the saddle points (two equal cylinders meet at a tangent there), a shape selector (`concave`, `sharp`, `convex`, `all`) still takes the whole seam, so the round runs all the way round without bead ends; the width there is the tangent length of the steepest part of the seam, so the round is softer (a larger radius) where the faces are nearly level. The same applies to `bevel` with a shape selector; an explicit selection (`concave and z>0.1`) is bevelled exactly as given.

## Extrude and inset

`extrude(faces, d, mode="normals", dir=)` moves the selected faces and joins them to the rest of the part with side walls (new faces tagged `cap` for the moved faces and `wall` for the sides). Both `extrude` and `inset` need their faces and amount: Blender's Extrude and Inset Faces start at 0 on the selected faces, which changes nothing, so there is no default to take.

- `mode="normals"` (default, Blender "Extrude Region and Shrink/Fatten" / "Along Normals"): every vertex moves along the angle-weighted average normal of its selected faces, scaled so each face moves `d` along its own normal (even thickness). A curved selection such as a sphere cap or the side of a cylinder grows an even shell instead of a sheared copy.
- `mode="region"`: the whole selection moves rigidly by `d` along its average normal, or along `dir=(x,y,z)` when given.
- `mode="individual"`: each connected flat group of faces moves along its own normal (Blender "Extrude Individual Faces"), each with its own walls.
- `d < 0` pushes the selection into the part (Blender "Extrude Manifold"): the swept volume is subtracted, so the result is a pocket and stays one closed solid. A distance that would push through the whole part is refused.

`inset(faces, amt, depth=0, individual=false, outset=false)` is Blender's Inset Faces. By default the whole selection is one region: a border `amt` wide runs around it once, measured along the surface (so it stays `amt` wide across curved faces), and the faces inside keep their own edges. `depth` then raises (`+`) or sinks (`-`) the inner part along its normals with even thickness. `individual=true` insets every face on its own (the old per-face behaviour). The compact dialect's `ins ID faces a [d]` and the Rust `Scene::inset` are the same region inset; add `individual` (`ins p sides 0.2 0 individual`, `Scene::inset_opts(..., true)`) for the per-face form; `outset=true` puts the border outside the selection, which then rises or sinks by `depth`. The inner faces keep their tags and gain `inner`; the border faces are tagged `rim`. Those two mark only the latest inset's faces: every inset also tags its own as `<name>_inner` and `<name>_rim`, where the name is `tag=`, or the tag the faces were picked by (`inset("tag:p2", ...)` gives `p2_inner`, `p2_rim`), or `inset1`, `inset2` ... in call order (`extrude` likewise: `<name>_cap`, `<name>_wall`). Two panels on one hull, each bevelled on its own rim: `h = sphere(1, segs=48) | scale(3,1,1) | imprint([(-0.85,0.1),(-0.15,0.1),(-0.15,0.6),(-0.85,0.6)], dir="top", tag="p1") | inset("tag:p1", 0.05, depth=0.03) | imprint([(0.3,-0.7),(1.4,-0.7),(1.4,-0.2),(0.3,-0.2)], dir="top", tag="p2") | inset("tag:p2", 0.04, depth=-0.03) | bevel("boundary(tag:p1_rim)", 0.008, segs=2) | bevel("boundary(tag:p2_rim)", 0.008, segs=2)`. Where the faces of a flat region fan out in thin slivers (boolean caps), the region is rebuilt from its offset outline, holes included. On a curved region whose outline crossed the faces (an `imprint`ed panel, with short edges and slivers along it), the offset border is imprinted through the faces instead, so the width is limited only by the region itself. A border that does not fit, or a depth that would fold the region, is refused with the reason.

```marmor
hull = loft([(z, [((0.8 + 0.3*cos(z))*cos(2*pi*k/40), (0.6 + 0.2*cos(z))*sin(2*pi*k/40)) for k in range(40)]) for z in range(-3, 4)], segs=40)
port = hull | tag("x>0.5 and z>-1.2 and z<1.2 and y>-0.4 and y<0.4", "panel") | inset("tag:panel", 0.05, depth=-0.04)
cap = sphere(1) | extrude("z>0.6", 0.1)
hatch = sphere(1, segs=48) | imprint([(-0.3,-0.3),(0.3,-0.3),(0.3,0.3),(-0.3,0.3)], dir=(0,0,-1), tag="panel") | inset("tag:panel", 0.03, depth=-0.02)
```

## Editing a selection

`transform(sel, move=(x,y,z), rot=(rx,ry,rz), scale=s|(sx,sy,sz), pivot=, falloff=, falloff_type=, along=, axes=, mirror=)` moves the vertices of a selection, like Blender's edit-mode grab, rotate and scale. This is the canonical spelling; `move`, `rot` and `scale` stay whole-part operations.

| Argument | Meaning |
| --- | --- |
| `sel` (first argument) or `faces=` | Face selector: the vertices of the matching faces move. |
| `edges=` | Edge selector: the edge end points move. |
| `verts=` | Vertex selector: `x>0.4`-style tests and `max_z` … `min_y` test the vertex; face words (`top`, `tag:cap`) select the vertices of those faces. |
| `move`, `rot`, `scale` | Applied about the pivot in the order scale, rotate (degrees, Euler XYZ as in `rot()`), move. `rot=a` is a turn about Z (or the normal), `scale=s` is uniform. At least one is required. |
| `pivot` | `"median"` (default, mean of the selected vertices), `"center"` (selection bounding-box centre), `"origin"`, or `(x,y,z)`. |
| `falloff`, `falloff_type`, `connected` | Proportional editing: every unselected vertex closer than `falloff` to the nearest selected vertex follows with weight `f(1 - d/falloff)`: `smooth` (default, 3t²−2t³), `sphere`, `root`, `inverse_square`, `sharp` (t²), `linear`, `constant`, `random` (linear times a fixed per-vertex random factor). The move and the rotation angle are scaled by the weight; the scale factor is interpolated from 1. `connected=true` measures `d` across the surface (Blender's "Connected Only", its geodesic distance), so the falloff does not jump across a gap. `projected=(x,y,z)` ignores distance along that direction (Blender's "Projected from View"). A vertex exactly at the radius is included, as Blender. |
| `along="normal"` | The values are in a frame whose Z axis is the selection's area-weighted average normal: `move=0.2` (a number is allowed here) moves 0.2 along it, `scale=(1,1,0)` flattens the selection along it, `rot=30` turns it about it. |
| `axes=((ax), (ay), (az))` | The frame as three perpendicular directions (Blender's orientation matrix: Local, Gimbal, View, Cursor or custom); `move=(0.3,0,0)` moves 0.3 along the first. Not with `along=`. |
| `mirror="x"\|"xy"\|...` | Mesh symmetry editing: the mirror counterparts of the moved vertices (across the planes through the origin) follow, and vertices on a mirror plane stay on it. |

After the move, faces keep their corners even when bent out of plane (as in Blender; only a face folded over or crossing itself is split into triangles, keeping its tags and material), vertices that land on one another are merged (so scaling a face to zero collapses it to an edge or point), and the result must still be a closed, outward-facing solid without self-intersections. Otherwise the call fails with the reason (`inside out`, `passes through another part of the solid near (x, y, z)`, `would tear or pinch`). The note line reports the number of vertices moved, by falloff, merged and triangulated.

```text
frustum = box(2, 2, 1) | transform("top", scale=0.5)
bump    = sphere(1) | transform(verts="z>0.9", move=(0, 0, 0.3), falloff=0.6)
lean    = box(1, 1, 1) | transform(edges="top_rim and x>0.4", move=(0.3, 0, 0))
flare   = cyl(1, 2) | transform("top", rot=(20, 0, 0), pivot="center")
```

### Vertex tools

These take the same selection (`sel`, `faces=`, `edges=`, `verts=`) and, where listed, the same `falloff=`, `falloff_type=` and `connected=` arguments, and run the same checks after the move.

| Tool | Blender | What it does |
| --- | --- | --- |
| `shear(sel, factor, axis="x", by="z", pivot="median"\|(x,y,z), falloff=)` | Shear | Each vertex moves along `axis` by `factor` times its distance from the pivot along `by` (axes `"x"`, `"-y"` … or `(x,y,z)`). Planar faces stay planar; the volume is kept. |
| `push_pull(sel, d, pivot=, falloff=)` | Push/Pull | Each vertex moves `d` away from the pivot (`d < 0` pulls toward it). |
| `shrink_fatten(sel, d, even=false, falloff=)` | Shrink/Fatten | Each vertex moves `d` along its normal (`d > 0` outward). A face selection uses the normals of the selected faces only, so a flat face moves straight out; `even=true` scales by the corner angle so the faces end up exactly `d` away (Offset Even). |
| `to_sphere(sel, factor=1, pivot=, falloff=)` | To Sphere | Each vertex moves toward a sphere around the pivot whose radius is the selection's mean distance from it; `factor` (0 to 1) blends from the current shape. |
| `merge(sel, at="center")` | Merge | Merges the selected vertices into one: `"center"` (their mean), `"collapse"` (each connected group to its own centre), `"first"` / `"last"` (the lowest / highest selected vertex in x, then y, then z order: Marmor has no selection history), or a point `(x,y,z)` (At Cursor). Faces left with fewer than three corners disappear. A selector string or `faces=` / `edges=` / `verts=` / `at=` picks this form; `merge(distance)` without them is Merge by Distance. |
| `hook(sel, to=(x,y,z), strength=1, falloff=)` | Hook modifier (applied) | Moves the selection so its median goes `strength` of the way to `to`; with `falloff=` the surroundings follow. |
| `snap(sel, to=part, mode="nearest"\|"project", dir=(0,0,-1), offset=0, falloff=)` | Snap to face | Puts each selected vertex on the other part's surface: the closest point (`nearest`, the default), or along `dir` (`project`, chosen automatically when `dir=` is given; the hit ahead wins, else the one behind), standing `offset` off along the surface normal. With `falloff=` the neighbours follow their nearest selected vertex. Vertices that miss stay put with a warning; if none reach the target it is an error. |

```text
lean   = box(2, 2, 1) | shear(verts="all", factor=0.5, pivot=(0, 0, -0.5))
fat    = box(2, 2, 1) | shrink_fatten("all", 0.1, even=true)
spire  = box(1, 1, 1) | merge("top")
base   = box(4, 4, 1)
foot   = box(1, 1, 1) | move(0, 0, 2) | snap("bottom", to=base)
```

## Progressive `spec_topic` domains

Query via `marmor spec --topic <name>`, `npx marmor-3d spec --topic <name>`, `GET /spec?topic=<name>`, `getSpecTopic(name)`, or MCP `inspect({ topic })`.

| Topic | Aliases | Exposed operators / behavior |
| --- | --- | --- |
| `bevel` | `bevel`, `fillet`, `extrude`, `inset` | `bevel(edges="all", w=0.1, segs=1, profile=0.5, mode="offset"\|"width"\|"depth"\|"percent"\|"absolute", angle=, clamp=true\|false\|"blender", affect="edges"\|"vertices", material=, face_strength=, mark_seam=, loop_slide=true, vmesh="grid"\|"cutoff", miter_outer="sharp"\|"patch"\|"arc", miter_inner="sharp"\|"arc", spread=0.1, corner_rule="blender"\|"inside", profile=[(1,0),...,(0,1)]\|"cornice"\|..., profile_sampling="curves"\|"straight"\|"even")`, `fillet(r=0.1, edges=sharp, segs=6)` (see [Bevel and fillet](#bevel-and-fillet)), `extrude(faces, d, mode="normals"\|"region"\|"individual", dir=)`, `inset(faces, amt, depth=0, individual=false, outset=false)` (see [Extrude and inset](#extrude-and-inset)) |
| `deform` | `deform` | `solidify(t=0.01, offset=-1, even=false, quality_normals=false, rim=true, rim_only=false, flip=false, clamp=0, angle_clamp=false, vgroup=, vgroup_factor=0, invert_vgroup=, material_offset=0, material_offset_rim=0, crease_inner=0, crease_outer=0, crease_rim=0, bevel_convex=0, shell_vgroup=, rim_vgroup=)` (Blender's Simple Solidify exactly, the default: offsets along angle-weighted vertex normals, Even Thickness, High Quality Normals, Fill Rim, Only Rim, Flip, Clamp and Angle Clamp, vertex-group thickness x (factor + (1-factor) x weight), the same vertices as Blender; `material_offset=` / `material_offset_rim=` shift the copied shell's / the rim's materials when the part has two or more (clamped to the last); `crease_inner=` / `crease_outer=` add a crease to the copy's / the original's open edges and `crease_rim=` creases the rim's edges across the thickness; `bevel_convex=` adds a bevel weight to convex edges (negative: takes it from concave ones; the copy's edges the opposite); `shell_vgroup=` / `rim_vgroup=` put the copied vertices / the rim's vertices in a vertex group with weight 1; `solidify(t, mitre=true)` or `open_top=` is Marmor's mitred shell; `solidify(t, mode="complex", thickness_mode="constraints"\|"fixed"\|"even", boundary="none"\|"round"\|"flat", flat_faces=false, merge_threshold=1e-4, ...)` is Blender's Complex Solidify exactly, for non-manifold parts too (fins, T-junctions, boxes sharing an edge), with the options above except `even=`, `quality_normals=` and `crease_*=`; `flat_faces=true` needs `vgroup=`), `deform("bend"\|"twist"\|"taper"\|"stretch", axis=, angle=, factor=, subdivs=, limits=, origin=, lock=, along=, sel=)` (Blender's Simple Deform with the same numbers; for `bend`, `axis=` is the rotation axis and `along=` the part's axis; see [Lattices and Simple Deform options](#lattices-and-simple-deform-options)), `deform("curve", path=, axis=)`, `deform("lattice", corners=[8 Vec3 points in (x,y,z) bit order])` or `deform("lattice", grid=(nu,nv,nw), offsets=\|points=, interp="bspline"\|"catmull_rom"\|"cardinal"\|"linear", bounds=)` (see [Lattices and Simple Deform options](#lattices-and-simple-deform-options)), `cast("sphere"\|"cylinder"\|"cuboid", factor=0.5, axis="z", radius=0, center=(0,0,0)\|"bounds", subdivs=0)` (Blender Cast / To Sphere: each vertex moves `factor` of the way to a sphere, a cylinder about `axis` or a cuboid centred on the bounding-box centre; `radius=0` = mean vertex distance, or the bounding box for a cuboid; `subdivs` adds flat midpoint levels first; faces keep their corners; results that fold, collapse faces or pass through themselves are refused), `smooth_verts(factor=0.5, iterations=1)` (Blender Smooth modifier / Smooth Vertices on the whole part: each pass moves every vertex `factor` of the way to the average of its edge midpoints; `0..=200` passes, `repeat=` alias; a closed part shrinks as it rounds; same refusals as `cast`), `displace`, `set_position` and the other deformers (see [Deformers and procedural textures](#deformers-and-procedural-textures)) |
| `curves` | `curves` | `bezier([(x,y,z), ...], segs=24)`, `spline(knots, cyclic=false, segs=12)` and the path functions in [Curves and paths](#curves-and-paths), `nurbs([(x,y,z), ...], degree=3, segs=32, weights=)`, `extrude2d(outer, z0, z1, holes=...)`, `sweep(profile2d, path3d, scale_end=1.0, twist=0.0, closed=false)`, `revolve(profile, segs=32, angle=360)` |
| `uv` | `uv`, `normals` | New parts are auto smoothed at 30 degrees (Blender's Shade Auto Smooth); `smooth()` (Blender's Shade Smooth: every edge smooth, marked sharp edges kept), `smooth(angle)` / `smooth(by_angle=true)` (Shade Auto Smooth at that angle / 30), `weight="angle"\|"area"` (corner-angle weighting as Blender's Shade Smooth by default; `"area"`, or the older `weighted=true`, also weights by face area), `flat()`, `unwrap(angle=45, margin=0.01)` and the island unwrap, `seam`, `clear_seam`, `seams_from_islands`, `pack_islands`, `uv_pin`, `average_island_scale`, `minimize_stretch`, `uv_map`, `uv_project`, `uv_warp`, `smart_project`, `lightmap_pack`, `follow_active_quads`, the UV editor tools (`uv_align`, `uv_weld`, `uv_merge`, `uv_snap`, `uv_stitch`, `uv_transform`, `arrange_islands`, `align_rotation`, `uv_randomize`, `uv_reset`, `uvs_rotate`, `uvs_reverse`, `copy_mirrored_faces`, `uv_map_remove`, `uv_overlap`) (see [UV tools](#uv-tools)), `mark_sharp`, custom normals, `weighted_normal`, `normal_edit` (see [Normals tools](#normals-tools)), `decimate(ratio=0.5, faces=)` |
| `remesh` | `remesh` | `remesh(voxel_size=0.1)` (Blender's default; `"auto"` or `0` = `diag/28`, recommended for small parts; `remesh(mode="blocks"\|"smooth"\|"sharp", depth=)` see [Generate modifiers](#generate-modifiers)), `bisect(normal=(0,0,1), offset=0.0, clear_inner=false)`, `knife(normal=, offset=, above=, below=)`, `imprint(outline\|part, dir=, tag=, through=)` (see [Knife and imprint](#knife-and-imprint)), `limited_dissolve(angle=5)`, `dissolve(sel)`, `make_planar()`, `split_nonplanar(angle=5)`, `split_concave()`, `delete_loose()`, `dissolve_degenerate(dist=1e-4)` (see [Dissolve and clean-up](#dissolve-and-clean-up)), `subdivide(n=1)` (flat midpoint subdivision, `0..=6` levels, as Blender's Subdivide: quads into 4 quads, triangles into 4 triangles, n-gons kept whole with the new edge vertices, concave quads ear-clipped first; no vertex moves, so the volume is unchanged; tags and materials kept, UVs dropped), `convex_hull()` / `convex_hull([(x,y,z), ...])` (3D convex hull of the part's vertices or of a point list as a new closed solid; hull triangles joined into quads at 40 / 40 degrees as Blender's Convex Hull, tagged `hull`; `planar=true` joins each flat region into one convex polygon; fewer than 4 points or a flat/linear set is an error), `triangulate(min_verts=4, quad_method="shortest")` (faces with at least `min_verts` corners become triangles: quads on the shorter diagonal, or Blender's other quad methods `"beauty"`, `"fixed"`, `"fixed_alternate"`, `"longest"` (same diagonals as Blender), n-gons ear-clipped so concave faces stay inside their outline; tags, materials and UVs kept), `load("path.glb\|obj\|stl", yup=, weld=true\|false\|distance)` (vertices in the file's order; see [Export and import formats](#export-and-import-formats)) |
| `edit` | `edit`, `select`, `selection` | `transform(sel, move=, rot=, scale=, pivot="median"\|"center"\|(x,y,z), falloff=r, falloff_type=, along="normal")` on a face selection (or `edges=` / `verts=`), `tag(sel, "name")`, the [vertex tools](#vertex-tools) `shear`, `push_pull`, `shrink_fatten`, `to_sphere`, `merge`, `hook`, `snap`, and the [extended selectors](#extended-selectors-faces-edges-and-vertices); see [Editing a selection](#editing-a-selection). |
| `scene` | `scene` | Multi-object scene graph export & rendering (`--scene` in CLI, `scene: true` in MCP `export` for `.glb`, `.gltf`, `.usdz`, `.usda`, `.blend`, `.obj`, `.3mf`, `.stl`, `.step`, `.png`, `.gif`, and `.svg`, `exportSceneBytes(format)` in JS/TS); `_`-prefixed locals and `del("name")`; `separate("name", by="loose"\|"material", prefix=)` replaces a multi-shell part by `name_1`, `name_2`, ... (largest volume first) or by `name_<material>` (material names lower-cased, other characters as `_`; each shell must have a single material), keeping the part's group; a part with one shell or one material is left as it is. |
| `surface` | `surface`, `surfaces` | Open-surface parts: `plane`, `circle`, `grid`, `delete`, `fill`, `extrude_edges`, `bridge`, `thicken` (see [Open surfaces](#open-surfaces)). |
| `attributes` | `attributes`, `attribute`, `attr`, `attrs`, `data` | Stored data layers: `attr`, `attr_remove`, reading attributes in expressions, `"attr:w>0.5"` selection, edge / vertex creases for `subsurf` (see [Attributes](#attributes)). |
| `materials` | `materials`, `material`, `mat`, `textures`, `texture`, `pbr` | Image textures of `mat`: colour, opacity, normal, roughness, metallic, AO / ORM, emissive and clearcoat maps, alpha modes, UV placement (see [Image textures](#image-textures)). |
| `painting` | `painting`, `paint`, `smart_mat`, `weathering`, `decal`, `decals` | Procedural materials, weathering, custom layers and decals, painted in 3D without UVs (see [Painting](#painting)). |
| `baking` | `baking`, `bake`, `game_ready`, `mesh_maps` | Turning paint into images, high to low baking, LODs and collision shapes, texture files per engine (see [Baking and game-ready assets](#baking-and-game-ready-assets)). |
| `materials_list` | `materials_list`, `material_list`, `smart_materials`, `presets` | Every smart material with what it is, what its colours change and its size in life (see [Materials](materials.md)). |
| `tiling` | `tiling`, `sheets`, `trim`, `texel` | Sharp textures at real size: `texel_density`, `tile_sheet`, `trim_sheet`, `uv_tile`, `uv_trim`, `uv_fit`, wireframe and density pictures, the first-person camera (see [Tiles, trim sheets and texel density](#tiles-trim-sheets-and-texel-density)). |
| `modifiers` | `modifiers`, `modifier`, `generate` | Blender's Generate modifiers: `merge`, `mirror` options, `symmetrize`, `array` options, `wireframe`, `screw`, `skin`, `poke`, `tris_to_quads`, `beautify`, `decimate` modes, `edge_split`, `remesh` modes (see [Generate modifiers](#generate-modifiers)). |
| `topo` | `topo`, `topology`, `loops` | Edit-mode topology: `loop_cut`, `subdivide_edge_ring`, `offset_edge_loops`, `edge_slide`, `vert_slide`, `spin`, paths as loose edges, bridge options, `face_from`, `rip_edge`, trim tools, open `imprint` lines, `connect`, `groove` (see [Edit-mode topology](#edit-mode-topology)). |
| `sculpt` | `sculpt`, `sculpting`, `multires`, `brush`, `brushes` | Multiresolution: `multires`, `multires_level`, `apply_base`, `rebuild_subdiv`, `unsubdivide`, `multires_apply` (see [Multiresolution](#multiresolution)). |
| `procedural` | `procedural`, `proc`, `nodes`, `scatter` | Geometry Nodes counterparts: `scatter`, `scatter_volume`, `points_of`, `inst(align=, rot_random=, scale_random=)`, `raycast`, `proximity`, `sample_surface`, `dist_to`, `bbox`, `volume`, `area`, `centroid`, `sdf`, `sdf_*`, `to_mesh`, `offset` (see [Procedural: points, sampling, volumes](#procedural-points-sampling-volumes)). |
| `fit` | `fit`, `reference` | Measured camera and reference fit: pixel-registered renders (`--view`, `--origin-px`, `--scale`, `--mode mask`), the calibration JSON schema, `marmor fit` / MCP `inspect({ fit })` and the per-view report. |

## Open surfaces

A part is a closed solid unless it was made by a surface primitive or a surface op; then it is an **open surface** (`PolyMesh.surface`). The kind is opt-in, so a solid that an operation opens by accident still fails strict mode.

| Script | Result |
| --- | --- |
| `floor = plane(4, 2)` | Flat 4 x 2 sheet in XY facing +Z, centred (`sy` defaults to `sx`; `at=`, `z0=`, `rot=` as for solids). |
| `disc = circle(0.5, segs=32, fill="ngon")` | Disc of `segs` edges, vertex 0 on +X; `fill="fan"` gives triangles around a centre vertex; `fill="none"` gives the ring as a closed path (see [Paths as loose edges](#paths-as-loose-edges)). |
| `net = grid(2, 2, nx=8, ny=4)` | Sheet of `nx * ny` quads (1–1000 per side; `ny` defaults to `nx`). |
| `cup = box(1, 1, 1) \| delete(top)` | Removes the selected faces (any face selector, e.g. `delete(faces="top or bottom")`; `verts="sel"` / `edges="sel"` remove every face using those vertices or edges); the result is a surface. |
| `lid = cup \| fill()` | Closes boundary loops with one n-gon each (`mode="fan"` for a triangle fan, `sides=n` for loops of at most n edges, `loops=[i, ...]` by index or `edges="sel"` for the loops those edges lie on; `mode="beauty"` and `grid_fill()` are under [Edit-mode topology](#split-join-fill-and-delete)). When no boundary is left the part is a solid again, wound outward. |
| `tray = plane(2) \| extrude_edges((0, 0, 0.5))` | Copies the open edges by the offset and joins them with quads; `extrude_edges(0.25)` grows a brim outward in the sheet's plane; `edges="sel"` extrudes only the open runs of selected boundary edges. |
| `can = circle(1, fill="ngon") \| bridge(circle(1, fill="ngon") \| move(0, 0, 2))` | Joins two boundary loops with a strip (`cuts=n` adds rings; unequal loops are zipped with triangles; `loops=(i, j)` picks loops, `edges="sel"` the two loops those edges lie on, across both parts). Two discs bridge into a closed cylinder. Blender's Bridge Edge Loops options: `twist=k` turns the vertex pairing k steps (right-handed about the line between the loops; Blender's Twist t turns it t+1 steps for t != 0), `cuts` with `interpolation="path"\|"linear"\|"surface"` (default path, smoothness 1, as Blender), `smoothness`, `profile`, `factor` shape the rings as `subdivide_edge_ring` (Blender's bridge calls the same code), `merge=true, merge_factor=0.5` welds the two loops into one instead (0 = at the first loop), and `loops=(i, j, k, l), mode="pairs"` bridges loops two by two (on a part a loop cannot be in two strips; chains of loops are made from paths). |
| `slab = net \| thicken(0.1)` | Alias of `solidify(t, offset=-1)`: offsets the sheet into a closed solid (offset `-1` grows behind the facing side, `0` centred, `1` in front). |

### Paths as loose edges

A part holds faces only, so Blender's loose edges and vertices (an unfilled circle, an extruded vertex, a wire loop) are paths: lists of points, closed when the last point repeats the first. `circle(r, segs, fill="none")` returns a closed path, `extrude_verts(part, "verts", (dx,dy,dz))` one 2-point path per selected vertex (`path | extrude_verts((dx,dy,dz), at="end"|"start")` extends a path), and these ops piped on a path (or a list of paths) build faces:

| Script | Result |
| --- | --- |
| `cap = circle(1, 8, fill="none") \| fill()` | One n-gon on a closed path (an open surface). |
| `band = circle(1, 8, fill="none") \| extrude_edges((0, 0, 0.5))` | A strip of quads along the path (`d` alone moves a closed path along its normal). |
| `tube = circle(1, 8, fill="none") \| bridge(circle(1, 8, fill="none", at=(0, 0, 1)), cuts=3, interpolation="path")` | Bridge Edge Loops between paths with every option above; several paths (`bridge([p2, p3, p4], mode="open"\|"closed"\|"pairs")`) chain by position as Blender (four coaxial circles: open 24 faces, pairs 16); `merge=true` returns the merged path. A closed chain of closed paths makes a solid (a ring of circles: a torus). |
| `vase = [(1, 0, 0), (1.2, 0, 1)] \| spin(360, 16)` | Spin of a path: a surface (or a solid for a closed profile), as `screw`. |

Facing of these sheets (one rule): a sheet swept from a path faces (path direction) x (sweep direction), so a counter-clockwise circle extruded up faces out and a path spun the right-hand way (`spin(360)`, Blender's Spin -360) faces as in Blender. A bridge between closed paths faces away from the paths' axis (in every `mode`; Blender's follows its internal loop order); between open paths it faces (direction of the first path) x (towards the second). `flip=true` on `spin`, `extrude_edges` and `bridge` of paths reverses a sheet; closed solids always face outward. (`screw` keeps Blender's Screw rule: its sheet faces away from the axis at the profile's farthest point; `flip=true` reverses it.)

`tube`, `sweep`, `loft`, `skin` and `extrude2d` take paths as before.

Boundary loops are numbered from 0 by centroid z, then x, then y. Transforms, `mat`, `color`, `smooth`, `flat`, `subsurf`, `deform`, and `mirror` / `array` / `radial` keep the kind (touching copies are welded unless `union=false`).

Surface invariants: manifold edges (`NM=0`), consistent winding, no degenerate faces, finite coordinates, and no self-crossing faces in strict mode. Open edges are allowed and reported. The observation line is `- floor: kind=surface V=4 F=1 S=ok NM=0 B=4 loops=1 area=8.000 bbox=... size=...`; lint skips the solid-only wall-thickness and aspect checks and measures contacts by surface distance.

Solid-only operations refuse surfaces with a message that says how to make one solid (`thicken(t)` or `fill()`): booleans with a surface on either side, `shell`, `bevel`, `fillet`, `extrude`, `inset`, `weld`, `remesh`, `bisect`, `knife`, `imprint`, `features()`, and `.step` / `.3mf` export; for the ops whose reason is known, the refusal says what the op relies on (an enclosed volume, a cap across the inside). The clean-up ops `limited_dissolve`, `dissolve`, `make_planar`, `split_nonplanar`, `split_concave`, `dissolve_degenerate` and `decimate` (every mode; its edge collapse holds the open border as Blender's) work on surfaces (boundary edges allowed, the result must stay a valid manifold surface). `.glb` (double-sided materials), `.obj`, `.stl`, `.png` and `.svg` export surfaces. When a surface is closed into a solid (`fill`, `bridge`, `thicken`, `merge` ...) its materials become single-sided again; pass `double_sided=true` to `mat` afterwards to keep both sides visible.

## Generate modifiers

Script equivalents of Blender's Generate modifiers. Each call is applied when its line runs (the script is the modifier stack). Every result is a valid solid or surface, or the call fails with the reason.

**Merge by distance (Weld modifier).** `merge(distance=0.0001, mode="all"|"connected", vgroup=, invert_vgroup=)` (alias `merge_by_distance(d)`) merges vertices closer than `distance` (default 0.0001, Blender's Merge by Distance; the Weld modifier's is 0.001) into their mean position; with `vgroup=` only vertices of weight above 0 take part (inverted: only those of weight 0), as Blender's Weld. `mode="connected"` only collapses edges shorter than `distance`. Faces that collapse below three corners are removed, and so are coincident face pairs: two shells that touch face to face become one closed solid with no inner wall. A surface whose open edges all close becomes a solid. A merge that would tear a valid part (a distance larger than a feature) is refused. The note line reports the vertices merged and faces removed. `merge(sel, at=)` with a selection (a quoted selector or `faces=`/`edges=`/`verts=`/`at=`) is the edit-mode Merge, a different tool: each selected group collapses to one point. Marmor's `weld(part, r)` is not Blender's Weld: it is a smooth union of two parts (see the deform topic); Blender's Weld modifier is `merge_by_distance(d)`.

**Mirror.** `mirror(x)` reflects the part and joins the copy to it. Like Blender's Mirror modifier with Merge on (distance 0.001), a part on one side of the plane that touches it is welded along the seam: vertices within 0.001 of the plane move onto it, the halves share them and the quads stay quads (no boolean). The faces lying in the plane, which Blender keeps as an inner wall, are removed, so the result is a clean solid. A solid that crosses the plane is joined with a boolean union instead, and the note line says so (`bisect=true` cuts it at the plane first, as in Blender). A part that is already symmetric about the plane is left as it is. `union=false` keeps the part and its reflection as two shells of one part (Blender with Merge off). Options:

| Argument | Meaning |
| --- | --- |
| `mirror(x, y, z)`, `mirror("xy")` | One mirror per axis, applied in order; two axes give four copies. |
| `point=(x,y,z)` | Moves the mirror planes from the origin to this point. |
| `normal=(nx,ny,nz)` | Mirrors across the plane through `point` with this normal (instead of axes). |
| `bisect=true` | Cuts the part at the plane first and keeps the side the normal points to; `flip=true` keeps the other side. The kept half is joined to its reflection along the cut (no boolean). |
| `merge=d` | The seam weld distance (default 0.001): vertices within `d` of the plane move onto it and the seam is welded. |

A part that touches the plane only along an edge or at a point would be non-manifold and is refused. Surfaces keep their kind.

`symmetrize(axis="x", side="-")` keeps one half and mirrors it onto the other (Blender's Symmetrize; `side="-"` is Blender's default "-X to +X", `"+"` the opposite). `normal=` and `point=` give any plane.

**Array.** `array(n, step)` keeps its original form and adds Blender's Array options:

| Argument | Meaning |
| --- | --- |
| `rot=(rx,ry,rz)`, `scale=s\|(sx,sy,sz)` | Per-step transform (Blender's object offset), about the world origin: copy `i` gets `p -> rot * (scale * p) + offset` applied `i` times. `array(12, (0,0,0.2), rot=(0,0,30))` is a spiral stair. |
| `relative=(rx,ry,rz)` | Offset in units of the part's bounding-box size, added to `step`. |
| `fit=L` | Instead of `n`: as many copies as fit, `floor(L / \|offset\|) + 1` (Blender's Fit Length). |
| `along=[(x,y,z), ...]` | Instead of `n`: as many copies as fit on the path (the last copy ends before the path does), then the result is bent onto the path with `deform("curve")` along the offset's main axis. |
| `merge=d` | Welds the vertices of touching copies within `d`; shared faces are removed, so a row of touching boxes is one solid without a boolean. |
| `start_cap=part`, `end_cap=part` | Extra parts placed one step before the first copy and one step after the last, joined like the copies. |
| `uv_offset=(u, v)` | Blender's Offset U / V: the UVs of copy `i` move by `i x (u, v)`. |

**Wireframe.** `wireframe(thickness=0.02, offset=0, replace=true, even=true, relative=false, boundary=false, vgroup=, invert_vgroup=false, vgroup_factor=0)` turns every edge into a strut and joins the struts at the vertices into one closed solid (its genus is edges − vertices + 1). Vertex positions follow Blender's Wireframe modifier: each vertex gets an inner ridge point at `-(1 - offset)/2 * thickness` along its (angle-weighted) normal and an outer one `thickness` further out, and each face corner one point inset by `thickness/2` in the face's plane and moved along the vertex normal to halfway between the ridges; a strut is the four-sided tube between them. `offset` from -1 to 1 moves the struts inside or outside the surface (0 centres them). `even=true` (Even Thickness) mitres the inset at corners so the strut keeps its width; `even=false` insets along the corner bisector. `relative=true` scales everything at a vertex by the mean length of its edges. Open edges of a surface get an outer strut side (Boundary), so a surface becomes a solid; `boundary=false` leaves them open and the result is an open surface. On a face too small for the full width the inset shrinks to 0.8 of the face's inradius, so the strut narrows there instead of overlapping as in Blender; a result that would pass through itself is refused. `replace=false` unites the struts with the original solid (Blender only adds the original mesh). `crease=w` (or `true` = 1; Blender's Crease Edges with `crease_weight`) gives the edges where neighbouring struts meet the crease weight `w` in the `crease_edge` layer, so a later `subsurf` keeps the struts square (`wireframe(0.1, crease=true) | subsurf(1)` matches Blender to 1e-6). `material_offset=n` adds `n` to each strut face's material index (clamped to the part's materials). `vgroup="g"` scales the thickness at each vertex by `vgroup_factor + (1 - vgroup_factor) * weight` (Blender's vertex group and Factor, default 0; `invert_vgroup=true` uses `1 - weight`). Faces are tagged `wire`.

**Screw.** `screw(profile, axis="z", angle=360, screw=0, steps=, iterations=1, origin=(0,0,0), flip=false)` sweeps a profile polyline about an axis (Blender's Screw modifier and Spin tool). Profile points are `(x, z)` pairs in the XZ plane, as for `revolve`, or `(x, y, z)` points. `axis` is `"x"`, `"y"`, `"z"` or a direction, through `origin`; `angle` is the turn per iteration in degrees (negative turns the other way), `screw` the rise along the axis per iteration, `steps` the segments per iteration (default 32 per full turn), and `iterations` repeats the turn and rise; `merge=d` welds profile points within `d` of the axis onto it (Blender's Merge). A closed profile (last point = first point) gives a solid: closed on itself for one full turn without rise, otherwise with flat end caps tagged `cap`. An open profile gives an open surface, unless its ends lie on the axis and it makes a full turn (then it is a closed solid, like `revolve`). Points on the axis are welded. Turns that overlap (a rise smaller than the profile's height) are refused. UVs are Blender's (as for a profile with a UV map): U grows by `1/steps` per step times the fraction of a turn per iteration, V is each profile point's height along the axis; `stretch_u=true` makes U run 0..1 over each iteration and `stretch_v=true` makes V run 0..1 over the profile's height (Stretch U / Stretch V); `calc_uvs=false` leaves none. End caps take the profile's own shape (distance from the axis, height). An open surface faces away from the axis at the profile point farthest from it, whichever way the profile runs and the angle turns (Blender with Calc Order on; with it off Blender's side depends on both); `flip=true` turns it the other way (Flip). Solids always face outward. Faces are tagged `screw`.

**Randomize.** `vertex_random(offset, uniform=0, normal=0, seed=0, sel=)` (alias `randomize`) is Blender's Randomize Vertices: each selected vertex, in index order, moves `offset x t` along a random direction, `t = uniform + (1 - uniform) x random`, the direction turned `normal` of the way toward the vertex normal. It uses Blender's own random numbers, so the same seed moves the same vertex as in Blender (checked to 5e-7, selections and the normal blend included).

**Build.** `build(fraction, reverse=false, random=false, seed=0)` keeps the first `floor(fraction x faces)` faces in face order (Blender's Build modifier at a frame, given as a fraction of its length), the last ones with `reverse=true`, or a seeded random selection; the result is an open surface.

**Poke, triangles to quads, beautify.** `poke(faces="all", offset=0)` adds a vertex at the centre of each selected face, moved `offset` along the face normal, and splits the face into a fan of triangles (Blender's Poke Faces). `tris_to_quads(angle=40, shape=40, faces=)` joins neighbouring triangles of the same material into quads where their normals differ by at most `angle` degrees and the quad's corners stay within `shape` degrees of a right angle; the flattest, squarest pairs go first and no vertex moves (Triangles to Quads). `beautify(angle=180, faces=)` flips the shared edge of triangle pairs whose normals differ by at most `angle` degrees when that makes the smallest angle of the two triangles larger, until nothing improves (Beautify Faces). Each refuses a result that would be invalid or pass through itself.

**Decimate modes.** `decimate(ratio)` is Blender's Collapse (its quadric cost, vertex placement and collapse order; faces are triangulated first, as Blender) and, as Blender's default (Triangulate off), joins the triangles left from one face that still share its diagonal back into that face (a lone pair only into a convex quad); `triangulate=true` keeps every triangle. With `vgroup="g", vgroup_factor=1, invert_vgroup=` the collapse follows Blender's vertex-group rule: an edge touching a weight-0 vertex never collapses, and every other edge's cost grows by its length x (2 - w1 - w2) x factor, so low weights keep their detail (the merged vertex takes the interpolated weight). `symmetry="x"|"y"|"z"` (or Blender's `use_symmetry=true, symmetry_axis=`) collapses every edge together with its mirror edge across that plane through the origin (edges on or across the plane collapse onto it), as Blender's; the triangles it collapses are Blender's triangulation, whose diagonals need not mirror (on a UV sphere they all lean one way), so the result can be a little off its mirror where Blender's is too (`sphere(1, segs=32)` at 0.3: up to 0.10 in Blender, 0.25 in Marmor; exactly symmetric at 0.5 in both). `decimate(mode="unsubdivide", iterations=1)` undoes subdivision levels (Blender's Un-Subdivide): on a mesh with the subdivision pattern (every quad a kept corner, two edge midpoints and a face centre, as `subdivide` and `subsurf` of quads and n-gons make; every triangle one of the four of a triangle split, as `subdivide` makes) each level removes the face centres and edge midpoints, joins the quads around each centre into one face and each four-triangle split into one triangle. A subdivided UV sphere (triangle poles) comes back exactly (Blender's heuristic stops part way on that case). Vertices do not move. It stops early when the pattern runs out and fails if the first level has none. `decimate(mode="planar", angle=5)` merges neighbouring faces whose normals are within `angle` degrees and removes vertices on nearly straight edges, open-boundary ones included (Blender's Planar mode; the same engine as `limited_dissolve`). `delimit=["material", "seam", "sharp", "uv"]` keeps those edges (Blender's Delimit, none by default: faces of different materials merge; `"normal"` is accepted and never applies, Marmor parts being consistently wound; `"tags"` keeps Marmor's face tags apart), `all_boundaries=true` removes every vertex left on two edges whatever its angle (All Boundaries; a face is never removed: it stops at a triangle, where Blender's can vanish). `angle=0` leaves the part as it is, as Blender's modifier.

**Edge split.** `edge_split(angle=30, by_angle=true, by_sharp=true, edges=)` splits the mesh along every edge whose faces meet at more than `angle` degrees (`by_angle=false` turns this off), along edges marked sharp (`mark_sharp`; `by_sharp=false` ignores the marks), and along the edges an `edges=` selector gives (with only `edges=`, just those). Each vertex is duplicated once per smooth fan of faces around it, so the patches between sharp edges come apart (Blender's Edge Split modifier). The shape does not change; the result is an open surface whose open edges are the split edges. With no edge to split the part is unchanged.

**Skin.** `skin(points, edges=, radius=0.25, root=, loose=, branch_smoothing=0, symmetry="x", smooth=false)` builds Blender's Skin modifier cage around a graph of points: the same vertices as Blender 5.1 (chains, branches, crosses and loops match vertex for vertex). `edges=[(i, j), ...]` joins points by index (default: a chain through the points in order). `radius` is one number, one `(x, y)` pair for every point, or one number or pair per point (Blender's per-vertex skin radius; default 0.25). `root=i` (or a list, one per island) picks the root that frames are propagated from (default: the lowest index of each island); `loose=[i, ...]` marks points loose (Mark Loose); `branch_smoothing` (0..1) relaxes the hulls at branch points; `symmetry` is the axes the hull quads are paired symmetrically about (`"x"`, `"xz"`, `"none"`); `smooth=true` is Smooth Shading. Each edge is cut into frames about one radius apart and bridged by quads; ends are capped; branch points are joined by the convex hull of their frames. A cage that is not a closed solid, or that passes through itself where branches are too close for their radii, is refused with the reason. Faces are tagged `skin`. Where a branch hull has a flat patch, Marmor may split it into triangles differently from Blender (same vertices), so `branch_smoothing` moves those vertices slightly differently. `skin(..., method="volume", radius=0.1, voxel=)` is the earlier construction: round cones per edge blended at the joints, meshed from the distance field (default voxel: a third of the smallest radius, 24 to 160 voxels across), every vertex on the exact surface, loops give holes; passing `voxel=` selects it too.

**Remesh modes.** `remesh(voxel_size=0.1)` is Blender's Voxel mode with its default voxel size; a part thinner than 0.2 (two voxels) uses the automatic size instead, and `voxel_size="auto"` (or `0`) picks `diag/28` for any part. The note gives the voxel and how many span the part's smallest side, and says when that is under 12 (a coarse result). `remesh(mode="blocks"|"smooth"|"sharp", depth=4, scale=0.9, sharpness=1, remove_disconnected=true, threshold=1)` are Blender's octree modes, a port of its dual-contouring remesher: the same vertices and quads as Blender 5.1 (measured on 61 cases). The octree has `2^depth` cells across the largest side divided by `scale` (depth 1 to 20, scale up to 0.99). `blocks` puts each surface cell's vertex at its centre (cubes); `smooth` at the mean of its edge crossings (rounded edges); `sharp` where the crossing planes meet (dual contouring), so flat faces, edges and corners stay sharp, falling back to the mean when that point is more than `sharpness` cells away. `remove_disconnected` (on, as Blender) drops pieces smaller than `threshold` x the largest. Where two cells touch only along an edge or at a corner, Blender's mesh shares that edge or vertex; Marmor gives each piece its own vertices so the part stays a valid solid. If `sharp` placement makes faces cross at such a pinch, the vertices around it (and, if that is not enough, the whole part) take `smooth` placement instead; the note counts them. The result is quads tagged `remesh`. `remesh(mode=..., voxel_size=)` keeps Marmor's older regular-grid version of the three modes.

**Quad remesh.** `remesh(mode="quad", faces=4000, preserve_sharp=false, preserve_boundary=false, symmetry=, seed=0, smooth_normals=false)` (Blender's QuadriFlow, with its defaults) rebuilds a part as a watertight all-quad mesh of about `faces` faces (tag `quad_remesh`); `preserve_boundary=true` keeps an open surface's boundary in place. As in Blender's operator the target can instead be `ratio=` (the current face count times the ratio) or `edge_length=` (the mesh area divided by the squared length); give only one of the three. `seed=` turns the field's starting frame (QuadriFlow's random seed: another seed settles the singularities elsewhere; the same seed always gives the same mesh) and `smooth_normals=true` shades the result smooth all over. With `preserve_sharp=true`, edges sharper than 30 degrees (`preserve_sharp=angle` sets the angle; the default `false` smooths everything, as Blender) and their corners (crease ends and crease turns over 30 degrees) are kept exactly. The surface is first remeshed into near-equilateral triangles at the target edge length (split, collapse, valence flips, tangential relaxation projected back onto the input, feature vertices sliding along the creases). The part is then split into regions between its feature lines, and each region gets its own layout. A developable patch bounded by feature loops gets a structured grid aligned to them: a ring between two loops of about the same length (a hole's or bore's wall) becomes a regular band of quads, one row per target spacing, with the two loops' vertices matched one to one; a patch with four corners and matching opposite sides (a plate's side, a gear's flank) becomes a plain grid. Wide smooth regions get the cross field, as in Instant Meshes / QuadriFlow: a 4-way orientation field smoothed over a multigrid hierarchy, aligned to the feature lines and pulled toward the principal curvature directions where they are distinct, and a position field that snaps each vertex to a lattice of the target spacing. Anything else is paired into quads from near-equilateral triangles. A local search then removes irregular vertices, every face is split once into quads and the result is relaxed on the input surface. A fold left in the lattice first has its surroundings remeshed and paired (up to two rounds), and so have a fold the relaxation alone makes and the spots where the lattice strays from the input by more than 1.25 times the pairing's distance (a shallow feature corner the lattice line cut); a region that still folds or strays falls back to pairing, and the whole part uses the plain pairing when that has fewer irregular vertices. With `preserve_sharp` off, a part with a hard edge (60 degrees or more, a gear or a box) still keeps its edges over 30 degrees as layout lines, since a smooth layout folds over them; Blender's QuadriFlow rounds them instead (a module-0.2 gear's teeth by about 0.1), and the note says how many were kept and names `preserve_sharp=true`. The face count lands within 5% of `faces` where the rows allow it: a narrow strip's rows change in whole steps, so up to three spacings are tried and the closest count is kept. `symmetry="x"|"y"|"z"` remeshes the positive half and mirrors it (the part must be mirror-symmetric about that plane). A target too coarse for a thin feature is retried at 1.5x and 2.25x the face count (the note says so). Against Blender 5.1's QuadriFlow at 2,000 faces with sharp edges kept, irregular vertices are about the same on hard-surface parts (16-tooth gear 166 against 170, a plate with a bore and six bolt holes 99 against 80, a filleted L bracket 21 against 14; QuadriFlow fills the gear's bore and pinches the bolt holes shut, Marmor keeps both), and more on smooth curved parts (boss 24, torus 31 against 16, 14; the default `sphere(1)` at 4,000 faces 143 against 8), where QuadriFlow's integer-consistent extraction is not done. It takes 0.4 to 1.7 s for 500 to 2,000 faces. The note reports faces, edge length, irregular vertices, the largest distance from the input, and the layout (how many regions got the cross field, structured grids, or the triangle pairing with the reason it was used).

<!-- fragment: `half` and `corner` stand for parts made earlier -->

```text
cage   = icosphere(1, subdivs=1) | wireframe(0.05)
stair  = box(1, 0.3, 0.05, at=(0.8, 0, 0)) | array(16, (0, 0, 0.18), rot=(0, 0, 22.5))
rail   = box(1, 0.3, 0.3) | array(5, relative=(1, 0, 0), merge=0.001, start_cap=sphere(0.2), end_cap=sphere(0.2))
chain  = torus(0.3, 0.06) | array(step=(0.5, 0, 0), along=bezier([(0,0,0), (2,2,0), (4,0,0)]))
body   = half | mirror(x, bisect=true)
quad   = corner | mirror("xy")
coil   = screw([(1.8,-0.2), (2.2,-0.2), (2.2,0.2), (1.8,0.2), (1.8,-0.2)], screw=1, iterations=4)
cup    = screw([(0,0), (1,0), (1.2,1.5)], steps=48)
tree   = skin([(0,0,0), (0,0,1), (0.5,0,1.5), (-0.5,0,1.5)], edges=[(0,1), (1,2), (1,3)], radius=[0.2, 0.15, 0.08, 0.08])
gem    = icosphere(1) | poke(offset=0.3)
tidy   = sphere(1) | triangulate() | beautify(20) | tris_to_quads()
cage2  = box(2,2,2) | subdivide(2) | decimate(mode="unsubdivide")
panels = cyl(1, 2) | edge_split(30)
lego   = sphere(1) | remesh(mode="blocks", depth=3)
crisp  = box(2, 1.5, 1) | cut(cyl(0.4, 2)) | remesh(mode="sharp", depth=5)
quads  = box(2, 1.5, 1) | cut(cyl(0.4, 2)) | remesh(mode="quad", faces=1500, preserve_sharp=true)
```

## Curves and paths

A path is a list of points, `(x, y, z)` or `(x, y)`. A closed path repeats its first point at the end; `tube`, `sweep` and `extrude2d` read such a path as a loop. A list of paths is a curve with several splines.

### Surface-following profiled trim

```text
host = cyl(0.12, 0.10, segs=96)
guide = [(-0.045,-0.16,0), (0.045,-0.16,0)]
profile = [(-0.005,0), (0.005,0), (0.004,0.004), (-0.004,0.004)]
trim = surface_trim(host, guide, profile, dir="+y", limit=0.08,
    tolerance=0.00015, step=0.02, max_triangles=16000)
```

Write the guide on a plane perpendicular to `dir` (default `"-z"`) outside the host. Give the closed cross-section as lateral distance to the right of travel and height opposite the ray direction. Use nonnegative heights and a backing edge at height zero. `closed=true` closes the guide. Paths that repeat their first point are also closed. Open guides have end caps. The result is a separate solid with UVs and a `surface_trim` face tag.

All distances are in model units. `limit` bounds the distance from the projection plane to the first hit. `step` bounds triangle edge spans in that plane. `tolerance` applies to ray-depth deviation sampled at triangle centroids and shared edge midpoints. The operation refines the triangles that need it and reports the largest final probe error and triangle count. A small step does not harm sharp corners of the guide: no ring is put inside the mitre of a corner. Choose a step small enough to sample the host features that matter. Sharp crossings, occlusion and changes smaller than the probe spacing need separate checks. Missing, grazing and back-facing hits, folded solids and budget overflows return errors. Per-part validity and pairwise contact are separate checks.

Use `sections=[(0,0.5,0.25),(0.37,1.5,2.5),(1,0.75,0.5)]` to vary the cross-section along the guide. Each station gives the fraction of guide length, the width multiplier and the height multiplier. The section at 37% of the length is 1.5 times as wide and 2.5 times as tall as the original profile. The backing stays at height zero. Stations are strictly ordered from 0 to 1, with up to 64 entries and positive finite multipliers. The sweep puts a ring at each station and interpolates the two multipliers independently between them. For a closed guide, give the same multipliers at both ends. With no stations, the section keeps its authored size.

### Bezier splines

`spline(knots, cyclic=false, segs=12)` evaluates a Blender Bezier spline to a path with `segs` steps per segment (Blender's resolution). Each knot is one of:

| Knot | Handles |
| --- | --- |
| `p` | Automatic (Blender's auto handles, computed from the neighbouring knots; open ends see a mirrored neighbour). |
| `(p, "auto")`, `(p, "vector")` | Automatic, or vector handles pointing a third of the way to the neighbouring knot (a sharp corner with straight segments). |
| `(p, left, right)` | Free handles at the given points. |
| `(p, left, right, "aligned")` | Each handle keeps its length; both turn to lie on the line through `left` and `right`. With `(p, left, right, "free", "aligned")` (left type, right type) the aligned right handle points away from the free left one. |

`cyclic=true` adds the closing segment, so the path ends on its first point. If every knot is 2D the path is 2D.

```text
loop  = spline([(2,0),(0,2),(-2,0),(0,-2)], cyclic=true)
hook  = spline([(0,0,0), ((1,0,0),(0.8,-0.2,0),(1.2,0.2,0),"aligned"), ((2,1,0),"vector"), (3,1,0)])
ring  = tube(loop, r=0.1)
```

### Path primitives and operations

| Function | Result |
| --- | --- |
| `circle_path(r, segs=32)` | Closed circle in XY, counter-clockwise from +X (2D points). |
| `arc_path(r, start=0, end=90, segs=16)` | Open arc in XY (degrees; counter-clockwise when `end > start`). |
| `spiral_path(r0, r1=r0, turns=1, h=0, segs=32)` | Spiral from radius `r0` to `r1` rising `h` (3D points); `segs` per turn. `r0 == r1` with `h > 0` is a helix. |
| `star_path(n=5, r_out=1, r_in=0.4*r_out)` | Closed star with `n` tips, first tip on +Y. |
| `rect_path(sx, sy=sx, r=0, segs=4)` | Closed rectangle centred on the origin, corners rounded to `r` with `segs` steps each (`r` up to half the shorter side). |
| `resample(path, n)`, `resample(path, length=d)` | `n` points spaced evenly by length (a loop keeps `n` distinct points), or points about `d` apart. |
| `trim(path, start=0, end=1)` | The part between two length factors (Blender's bevel start / end factors). The result is open. |
| `reverse(path)` | The path the other way (Blender "Switch Direction"). |
| `subdivide_path(path, n=1)` | `n` evenly spaced points added in every segment. |
| `smooth_path(path, factor=0.5, iterations=1)` | Each pass moves every point `factor` of the way to its neighbours' midpoint; open ends stay. |
| `fillet_path(path, r, segs=4)` | Every corner rounded with a tangent arc of radius `r`. A corner whose segments are too short gets the largest radius that fits, with a warning. |
| `offset_path(path, d)` | Offset in the XY plane with mitred corners (very sharp outer corners are bevelled). Loops move outward for `d > 0` whatever their winding; open paths move to the left of their direction. An offset that would flip a segment or make the path cross itself is refused. |
| `join_paths(a, b, ...)`, `join_paths([a, b, ...])` | One path through all of them; a shared end point is kept once, a gap becomes a straight segment. `a + b` keeps every point, which lists of radii need. |
| `path_length(path)` | Length (a list of paths: the total). |
| `pick(list, i)` | Item `i` of a list: one path of a curve, one point of a path; `i < 0` counts from the end. |

Path operations take a path or a list of paths (each path is processed) and also work as pipe steps, as do `move`, `rot` and `scale`:

```text
frame = extrude2d(rect_path(4, 2, r=0.5) | offset_path(0.2), 0, 0.3)
coil  = tube(spiral_path(1, 1, 3, 2), r=0.1)
star  = extrude2d(star_path(5, 1, 0.4) | fillet_path(0.1, 6) | move(3, 0, 0), 0, 0.2)
arch  = tube(arc_path(2, 0, 180) | rot(90, 0, 0), r=0.1)
```

### Several splines in one curve

- `tube([a, b], r=)` and `sweep(profile, [a, b])` build one solid per path; solids that overlap are joined with a union.
- `extrude2d([outer, hole, island], z0, z1)` fills closed loops like a Blender 2D curve: a loop inside an odd number of other loops is a hole. `extrude2d` also takes a 3D path (z is dropped) and a path that ends on its start point.

### NURBS knot modes and presets

| Call | Blender equivalent | What it does |
| --- | --- | --- |
| `nurbs(points, degree=3, segs=32, weights=, knots="endpoint")` | NURBS curve, Endpoint on | Clamped knots: the curve starts on the first point and ends on the last. This is the default and the earlier behaviour. |
| `nurbs(..., knots="uniform")` | Endpoint and Bezier off | Uniform knots: the curve starts and ends inside the control polygon. |
| `nurbs(..., knots="bezier")` | Bezier on | Every `degree` points make one Bezier segment through the shared points. Needs `1 + degree * k` points. |
| `nurbs(..., cyclic=true)` | Cyclic U | A closed periodic curve. The path repeats its first point, so it goes into `tube`, `sweep` and `extrude2d` as a loop. |
| `nurbs(..., resolution_u=12)` | Resolution Preview U | Instead of `segs`: Blender's sampling, `resolution_u` points per span, `resolution_u * (points - 1)` points on an open curve (ends included) and `resolution_u * points` around a cyclic one. |
| `nurbs_circle(r=1, segs=32)` | NURBS Circle | Path on the exact rational quadratic circle (spaced by the NURBS parameter, as Blender samples it). |
| `nurbs_sphere(r=1, segs=32)` | NURBS Sphere | Closed solid from the exact rational net; every vertex lies on the sphere. |
| `nurbs_torus(R=1, r=0.25, segs=32)` | NURBS Torus | Closed solid; every vertex lies on the torus. |
| `nurbs_cylinder(r=1, h=2, segs=32)` | NURBS Cylinder | Open tube surface centred on the origin, without caps; `\| fill()` closes it. |

`nurbs_surface(net, degree=(du, dv))` already sets the order per direction.

### Hand-laid cages

`polyhedron(points, faces, tags=, weights=)` builds a mesh from its points and faces (Blender's `from_pydata`), for shapes whose edge loops are planned: a character to be rigged, a cage for `subsurf`.

```text
wedge = polyhedron([(0,0,0),(2,0,0),(2,1,0),(0,1,0),(0,0,1),(0,1,1)],
  [[0,3,2,1],[0,1,4],[3,5,2],[0,4,5,3],[1,2,5,4]], tags=[("ramp", [4])])
```

- **Faces** list point numbers from 0, counter-clockwise seen from outside; faces that share an edge run opposite ways along it. A closed cage is a solid (turned round when all its faces look inwards), an open one a surface.
- **`tags=[("name", [face, ...]), ...]`** names faces, for `faces="tag:name"` in paint and selections.
- **`weights=[("bone", [(point, weight), ...]), ...]`** writes one vertex group per bone. `subsurf` blends them along with the points, so weights set loop by loop on the cage bend smoothly on the finished mesh; add the bones with `armature(bones=[...], weights="none")`.
- A face or point that does not fit is refused by its number.

```marmor
blob  = extrude2d(nurbs([(1,0), (0,1), (-1,0), (0,-1)], cyclic=true, segs=64), 0, 0.2)
hoop  = tube(nurbs_circle(3, segs=48), r=0.1)
donut = nurbs_torus(2, 0.5, segs=48)
```

### Text from font files

`text3d("Text", size, depth, font="path.ttf")` builds text from a TrueType or OpenType font (quadratic and cubic outlines, holes, lowercase, any character the font has). The layout follows Blender's Text object rule for rule (`vfont_to_curve` in Blender 5.1), so the same font and settings give the same glyph positions: measured on Arial, glyph bounds agree with Blender's converted mesh to within 1e-6 of the size. Without `font=` the built-in block font is used, as before.

**Size.** `size` is Blender's Size: the font's bounding box (from its lowest descender to its highest accent, the `head` table box) is `size` tall, so Arial's capitals are about 0.54 of it. The built-in block font follows the same rule: its glyphs, which have no descenders, are `size` tall. Spacings, offsets in a glyph and the underline are in units of the size.

| Option | Default | Blender equivalent | What it does |
| --- | --- | --- | --- |
| `size` | 0.5 | Size | See above. |
| `depth` | 0.1 | Extrude (twice) | Extrusion along +Z, from z = 0 to `depth`. |
| `extrude` | none | Extrude | Instead of `depth`: the solid spans z = -extrude..extrude, like Blender. |
| `align` | `"left"` | Align X | `"left"`, `"center"`, `"right"`, or with a text box `"justify"` (stretches the spaces of wrapped lines) and `"flush"` (spreads the characters of every line). The line width ends at the last character's advance. The default is a Blender Text object's; the built-in block font keeps its centred layout. |
| `align_y` | `"top_baseline"` | Align Y | `"top_baseline"` (first baseline on y = 0), `"top"`, `"center"`, `"bottom_baseline"`, `"bottom"`; inside the text box when there is one. |
| `spacing` | 1 | Character Spacing | Above 1 adds `(spacing - 1) / 2` of the size after each character; below 1 scales each advance. |
| `word_spacing` | 1 | Word Spacing | Multiplies the advance of spaces. |
| `line_spacing` | 1 | Line Spacing | Baseline-to-baseline distance in units of the size. Lines are split at `\n` in the string; a tab moves to the next multiple of 2 sizes. |
| `offset_x`, `offset_y` | 0 | Offset X, Y | Moves the layout (model units). |
| `shear` | 0 | Shear | Slants each glyph: x += shear * y. |
| `box=(x, y, w, h)`, `box=(w, h)`, `boxes=[...]` | none | Text Boxes | Text boxes: x, y of the top-left corner, width (0 = no wrapping) and height (0 = unlimited); `(w, h)` is a box at (0, 0). Words wrap at spaces and hyphens; text flows from one box to the next. |
| `overflow` | `"none"` | Overflow | `"none"`, `"scale"` (shrinks the text until it fits the boxes, like Scale to Fit), `"truncate"` (drops the lines past the last box). |
| `underline`, `small_caps`, `bold`, `italic` | false | Character format | `true` for the whole text or character ranges `[(start, end), ...]` (end exclusive, counted after `\n` becomes a newline). |
| `underline_position`, `underline_height` | 0, 0.05 | Underline Position, Thickness | In units of the size. Underlines of neighbouring characters join into one strip. |
| `small_caps_scale` | 0.75 | Small Caps Scale | Lowercase letters with `small_caps` are drawn as capitals at this scale. |
| `bold_font`, `italic_font`, `bold_italic_font` | the regular font | Bold, Italic, Bold & Italic fonts | Font files for the characters marked `bold` / `italic`. |
| `kerning` | false | (none) | Blender applies no font kerning; `kerning=true` applies the font's `kern` table, or its GPOS pair kerning when it has no `kern` table. |
| `resolution` | 6 | Resolution Preview U | Points per curved outline segment. Blender's default is 12; at 12 the vertices are Blender's. |
| `fill` | `"both"` | Fill Mode | With `extrude=`: `"both"` (closed solid), `"front"` or `"back"` (only that cap), `"none"` (walls only); anything but `"both"` gives an open surface part. Flat text (no extrude, no bevel) is one face looking up, except with `"none"`, which is refused. |
| `bevel_depth`, `bevel_resolution` | 0, 4 | Bevel Depth, Resolution (Round) | Blender's round bevel: the outline grows by the depth and the text spans z = -(extrude + depth)..extrude + depth, with `bevel_resolution` steps per quarter. With `fill="none"` and no extrude it is a round tube around each outline. |
| `offset` | 0 | Offset | Moves the outline out (or in, when negative) along Blender's mitred normals. An offset or bevel that folds a stroke or gap is refused. |
| `bevel`, `bevel_segs` | 0, 1 | (Marmor) | Rounds the front and back outline edges in `bevel_segs` steps (1 = chamfer). The bevel cuts into the glyph instead of growing it, so it must be under half the depth, and a glyph with strokes or gaps narrower than twice the bevel is refused. |
| `path` | none | Text on Curve | Follows an XY poly path like Blender's Text on Curve: each character's origin sits on the path at its layout position, turned to the path direction at its middle; text longer than the path is squeezed onto it, shorter text is placed by `align` (`"flush"` stretches it to the path). Glyphs stay rigid. |
| `bend=true` | false | Curve modifier | With `path`: bends the glyph outlines along the path like a Curve modifier on the text (deform axis +X, x measured from the path start, y across it). The path must be flat (one z); a bend tighter than the text is refused. Use this rather than `deform("curve")` on extruded text: bending the finished solid moves only the vertices, and the long straight triangles of the caps then cut through each other, which `deform` refuses. |

`text_path("Text", size, font=, ...)` takes the same layout options and returns the laid-out outlines (and underline strips) as a list of closed 2D paths (outer loops counter-clockwise, holes clockwise), ready for `extrude2d`, `tube` or `sweep`.

`fill`, `bevel_depth`, `bevel_resolution` and `offset` give Blender's geometry and go with `extrude=` (not `depth`); they do not combine with Marmor's `bevel`. With `resolution=12` the meshes have Blender's vertices.

A font is read like `load()`: an attached asset first, otherwise a file, which needs file access (`--no-fs` refuses it, `--allow-import-dir` limits it to one folder). A character the font has no glyph for is an error. Where glyphs overlap (negative spacing, an underline through descenders) Marmor joins them into one solid; Blender keeps the overlapping pieces.

<!-- fragment: needs the font files -->

```marmor
sign  = text3d("Hello\nworld", 1, 0.2, font="fonts/Inter.otf", align="left")
para  = text3d("The quick brown fox jumps over the lazy dog", 0.3, font="fonts/Inter.otf", extrude=0.02, box=(0, 0, 2, 1), align="justify", overflow="scale")
title = text3d("Bold title", 0.5, font="fonts/Inter.otf", bold=[(0, 4)], bold_font="fonts/Inter-Bold.otf", underline=true)
label = text3d("Marmor", 0.5, 0.05, font="fonts/Inter.otf", bevel=0.004, bevel_segs=2)
badge = text3d("Marmor", 0.5, font="fonts/Inter.otf", extrude=0.03, bevel_depth=0.005, bevel_resolution=3)
facia = text3d("OPEN", 0.5, font="fonts/Inter.otf", extrude=0.03, fill="front")
ring  = text3d("AROUND", 0.4, 0.1, font="fonts/Inter.otf", path=arc_path(3, 180, 0, segs=64), align="center")
wave  = text3d("bent", 0.4, 0.1, font="fonts/Inter.otf", path=[(0,0,0), (1,0.3,0), (2,0,0)], bend=true, align="left")
```

### Metaballs

`metaball(elements, threshold=0.6, resolution=0)` builds Blender's metaball surface as a closed solid. Each element adds `stiffness * (1 - d² / r²)³` within its radius `r`, where `d` is the distance to the element's core. The surface is where the sum equals `threshold`.

An element is `(shape, (x, y, z), radius[, stiffness=2[, negative=false[, size[, rot]]]])`:

| Shape | Core | `size` |
| --- | --- | --- |
| `"ball"` | a point | not used |
| `"capsule"` | a segment along local X | half-length (default 0.5) |
| `"plane"` | a rectangle in local XY | half-sizes x, y (default 0.5) |
| `"cube"` | a box | half-sizes (default 0.5) |
| `"ellipsoid"` | a point, distance scaled per axis | axis scales (default 1) |

`size` is a number or `(x, y, z)`; `rot` is `(rx, ry, rz)` in degrees. A negative element subtracts its field. `resolution` is the grid cell size; 0 picks the smallest radius / 8. The mesh is made with marching tetrahedra, so it is always closed and manifold.

One ball of radius `r` alone gives a sphere of radius `r * sqrt(1 - (threshold / stiffness)^(1/3))`, which is smaller than `r` (about 0.57 r with the defaults), as in Blender.

```marmor
blob = metaball([("ball", (0,0,0), 2), ("ball", (1.5,0,0), 1.5), ("capsule", (0,0,1.5), 1, 2, false, 1, (0,0,90))], resolution=0.08)
dent = metaball([("ball", (0,0,0), 2), ("ball", (0,0,1.2), 1, 2, true)])
```

### Mesh to curve

These calls read paths off a part, like Blender's Convert to Curve on a mesh. Each returns a list of paths (largest first); a closed loop repeats its first point. Use `pick(paths, i)` for one of them.

| Call | Blender equivalent | What it returns |
| --- | --- | --- |
| `section_path(part, z=0, normal=(0,0,1))` | Bisect, then Convert to Curve | The loops where the plane `normal · p = z` cuts the part. Loops run counter-clockwise seen from the `normal` side around material and clockwise around holes, so `extrude2d` rebuilds the section with its holes. An open surface can also give open chains. |
| `boundary_paths(part)` | Select Boundary Loop, then Convert to Curve | The open boundary loops of a surface part. A closed solid has none, and the call fails. |
| `edge_path(part, "selector")` | Select edges, Separate, Convert to Curve | The edges an edge selector picks (`"top_rim"`, `"sharp"`, `"loop((x,y,z))"`, ...), chained into paths. A chain ends where the selection ends or branches. |

The paths go into `tube`, `sweep`, `extrude2d` and `loft`. `loft` takes a flat 3D path as a section; its z is the section height.

```marmor
_p = pipe(2, 1, 4, segs=32)
washer = extrude2d(section_path(_p, 1.5), 0, 0.2)
rim    = tube(edge_path(cyl(1, 2, segs=24), "top_rim"), r=0.05)
frame  = tube(boundary_paths(grid(4, 2, 4, 2)), r=0.05)
```

### Curve geometry

These options shape the solid a path is turned into, like the geometry panel of a Blender curve (bevel depth, radius, tilt, taper, fill mode, extrude).

| Option | On | Blender equivalent | What it does |
| --- | --- | --- | --- |
| `r=` | `tube`, `sweep`, `ribbon` | Bevel depth and point radius | Section size along the path (radius for `tube`; profile scale for `sweep` and `ribbon`). |
| `taper=` | `tube`, `sweep`, `ribbon` | Taper object | Multiplies the size. 0 at an open end ends the solid in a point. On `sweep` a single number is the end scale, as `scale_end=`. |
| `tilt=` | `tube`, `sweep`, `ribbon` | Point tilt | Rolls the section about the path, in degrees. |
| `twist=` | `sweep`, `ribbon` | (none) | Total roll from start to end, in degrees, added to `tilt`. On a closed path it must be a multiple of 360. |
| `fill="half"` | `tube` | Fill mode Half | Keeps the half of the round section on +Z of the start frame, with a flat floor (a closed D-shaped solid). Takes flat caps only. With `bevel_resolution=` `fill` takes Blender's meanings instead (below). |
| `corners="blender"` | `tube`, `sweep`, `ribbon` | (default behaviour) | Marmor mitres the corners of a poly path by default: the section is stretched onto the mitre plane so both runs keep their exact cross-section (a constant wall, as an engineering part needs). Blender places the unscaled section square to the bisector instead, so the corner is thinner by cos(turn / 2). `corners="blender"` does that, in Blender's minimum-twist frames, and gives Blender's vertices. |
| `ribbon(path, w=0.1, profile=)` | (call) | Extrude on a curve with no bevel; open bevel profile | Sweeps an open profile into an open surface part (one or two boundary loops). The default profile is a straight line `w` wide, from bottom to top across the path; like Blender's extruded curve, its faces point to the left of the direction of travel (same vertices and winding as Blender). |

A size value is one of the following:

- One number, the same everywhere.
- A list with one number per path point.
- A shorter list of numbers, spread evenly over the path length.
- A list of `(t, value)` pairs, where `t` is the length factor from 0 to 1. The value is linear between pairs.

**Blender's bevel rules.** `tube(path, r=0.2, bevel_resolution=4)` builds a bevelled curve exactly as Blender does, and gives the same vertices (measured within 6e-6 on poly, Bezier and NURBS curves):

- `bevel_resolution=k` (0 to 32): the round section has 4 + 2k points, starting where Blender's does.
- `bezier=[p0, h0, h1, p1, h1', h2, p2, ...]` (instead of a path): Bezier control points sampled with `resolution_u` points per segment (default 12), ends along the handles.
- `nurbs=[...]` with `degree=3`, `knots=`, `weights=`, `resolution_u=`: sampled with Blender's rule, ends along the first and last control legs. A cyclic `nurbs(..., resolution_u=)` path works as a plain path.
- `fill="full"|"half"|"front"|"back"`: Blender's fill mode. Half, front and back are open quarter and half sections (open surface parts) on the left of the direction of travel.
- `extrude=` (Blender's Extrude: the section is split and stretched by it), `fill_caps=true` (caps on an open path), `tilt=` (degrees, one value or one per point), `r=[...]` (one radius per point, depth 1), `taper=` (values or `(t, value)` pairs read at the point index fraction, as Blender does), `closed=`.
- No corner scaling and Blender's minimum-twist frames; face normals point out of the section like Blender's.

Size 0 is allowed only at the two ends of an open path. A closed path (one that ends on its start point, or `closed=true`) is joined without a twist at the seam. A sweep whose sections pass through each other, for example a bend tighter than the section, is refused with an error.

```marmor
horn = tube(spline([(0,0,0), (1,0,1), (0,0,2)]), r=0.3, taper=[1, 0])
vase = tube([(0,0,0), (0,0,1), (0,0,2), (0,0,3)], r=[0.5, 1, 0.6, 0.8], segs=32)
rail = tube(arc_path(2, 0, 180), r=0.2, fill="half")
road = ribbon(circle_path(4, 64), w=1, tilt=90)
beam = sweep([(-0.2,-0.1), (0.2,-0.1), (0.2,0.1), (-0.2,0.1)], spiral_path(1, 1, 2, 2), tilt=[0, 90], r=[1, 0.5])
wire = tube(bezier=[(0,0,0), (0.3,0,0.4), (1,0.3,1.2), (1.5,0.5,1)], r=0.05, bevel_resolution=4)
trim = tube([(0,0,0), (2,0,0), (2,2,1)], r=0.2, bevel_resolution=3, fill="half", fill_caps=false)
```

## Knife and imprint

These operations add edges to a part without changing its shape: the volume stays the same to rounding, no vertex of the part moves, and the result is still one closed solid. They give later operations (`inset`, `extrude`, `mat`) a face region to work on.

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `imprint(outline, dir=(0,0,1), tag="panel", through=false)` | Knife Project | Projects a closed outline along `dir` onto the part and splits the faces it crosses along the projected curve. The enclosed faces seen from `dir` get `tag`. With `through=true`, the enclosed faces on every side get it. Without `tag=` they get `panel` and the call's own `panel1`, `panel2` ... in call order, so `inset("tag:panel2", ...)` picks one panel and `tag:panel` all untagged ones. |
| `imprint(outline, ..., snap=d)` | (Marmor) | Off by default (the outline is cut exactly where it is drawn, as Blender's Knife Project). With `snap=d` (model units), an outline corner within `d` of a vertex of the part, seen from `dir`, moves onto that vertex, otherwise one within `d` of an edge, or of a diagonal of a non-flat face (the cut works on its triangles), moves onto it, so the cut leaves no edge about `d` short there (such an edge makes a later `thicken` or `shell` fail). The note says how many corners moved. Refused when two corners of one outline would land on the same point or the outline would cross itself. Without `snap=`, when the result has an edge shorter than 1e-4 of the part at a corner, one note names the closest such corner and counts the others: `imprint: an outline corner passes 0.018 from a mesh face diagonal near (...) and leaves an edge 0.021 long; snap=0.05 would put it on the face diagonal`. Open lines (`closed=false`) take `snap=` too. |
| `imprint(part, tag="panel")` | Intersect (Knife) | Splits the faces along the curve where `part`'s surface crosses this one. The faces inside `part` get `tag`. Nothing is removed and `part` is unchanged. |
| `knife(normal=(0,0,1), offset=0.0, above=, below=)` | Bisect without clearing or filling | Splits every face the plane `normal · p = offset` crosses and keeps both halves in one part. The optional `above` tag goes to faces on the `normal` side, and `below` to the rest. |
| `imprint(lines, closed=false, ...)` | Knife with an open path | Scores open polylines into the faces; see [Open cut lines and grooves](#open-cut-lines-and-grooves), which also covers `connect` and `groove`. |

**Outline coordinates.** An outline is a list of `(x, y)` points, or a list of such lists (one outline each). It need not repeat its first point and may be concave, but it must not cross itself. The points lie in the plane facing `dir`, with the world origin at `(0, 0)`. The right and up axes are the same as in the render views:

| `dir` | Right | Up |
| --- | --- | --- |
| `"top"`, `(0,0,1)` | +X | +Y |
| `"bottom"`, `(0,0,-1)` | -X | +Y |
| `"front"`, `(0,-1,0)` | +X | +Z |
| `"back"`, `(0,1,0)` | -X | +Z |
| `"right"`, `(1,0,0)` | +Y | +Z |
| `"left"`, `(-1,0,0)` | -Y | +Z |
| Any other vector | `up × dir` | World +Z made perpendicular to `dir` (+Y when `dir` is within about 8° of vertical) |

`dir` also accepts the axis names `"x"`, `"-x"`, `"y"`, `"-y"`, `"z"` and `"-z"`.

**What gets tagged.** With `through=false`, a face is tagged when it lies inside the outline's prism, its normal points towards `dir`, and nothing else of the part lies in front of it along `dir`. Cuts that separate no tagged region are not kept: on flat faces they merge back, so the back of the part keeps its original faces. A face that already had tags keeps them, and new faces keep the tags, material and lineage of the face they came from. UVs survive only on faces the cut does not cross.

**Faces produced.** The fragments of each cut face are merged back into simple polygons, one region per class. A square outline inside a box's top face gives one quad panel and two polygons around it. On a curved surface, every source face the curve crosses is split along the curve. Seam points that would sit in the middle of a straight edge are dissolved.

**Examples.**

<!-- fragment: `loft(...)`, `ball`, `plate` and `bolt_head` stand for parts made earlier -->

```text
panel = box(2, 2, 1) | imprint([(-0.5,-0.4),(0.5,-0.4),(0.5,0.4),(-0.5,0.4)]) | extrude("tag:panel", 0.05)
hull = loft(...) | imprint([(1.2,-0.15),(2.8,-0.15),(2.8,0.1),(1.2,0.1)], dir="front", tag="hatch") | mat("dark", color=(0.2,0.2,0.2), tag="hatch")
vents = ball | imprint([[(-0.5,-0.2),(-0.1,-0.2),(-0.1,0.2),(-0.5,0.2)], [(0.1,-0.2),(0.5,-0.2),(0.5,0.2),(0.1,0.2)]], dir="front", tag="vent")
dent = plate | imprint(bolt_head, tag="seat")
halves = sphere(1) | knife(normal=(0,0,1), offset=0.25, above="cap", below="body")
```

**Notes.**

- Each call adds a note (`imprint: faces 66->90 (+18 seam verts); tag 'panel' on 13 faces, area 0.4050`). It adds a warning when no face was tagged.
- The shape stays exact, so on a faceted surface an outline side passing a facet corner closely (closer than about 1e-4 of the part's size) leaves a short edge there. `dissolve_degenerate(d)` with `d` just above that length, for example `1e-4 * size`, removes them in one pass and keeps the tags (`merge(d)` does too, but a chain of three close points can need a second pass); the outline moves by less than `d`. On QA's grooved hull (size 6) `dissolve_degenerate(0.0006)` after both panels leaves no edge under 6e-4.
- An outline edge, or a face of the tool part, that lies exactly in the plane of a face of the part is refused. The error says `coplanar`; move the outline or the tool slightly.
- The cut uses the exact-predicate boolean kernel. A tool edge that lies exactly in a face of the part is handled by moving the tool by 1e-6 of the model size (the part's surface does not move).

**Recipe: a plate, doubler or skin patch on a curved part.** Do not grow a skin of the hull and cut the hull out of it (two surfaces that only coincide by construction z-fight or leave slivers). Imprint the outline on the part, copy those faces into a new part with `separate(..., keep=true)` and thicken them outward. The plate's inner face is then the part's own facets, so the two parts touch flush and the lint stays clean:

```text
h = sphere(1, segs=48) | scale(3,1,1) | imprint([(-0.5,-0.3),(0.5,-0.3),(0.5,0.3),(-0.5,0.3)], dir="top", tag="pl")
separate("h", by="selection", faces="tag:pl", keep=true, prefix="plate")
plate = plate | thicken(0.03, offset=1) | bevel("boundary(tag:outer)", 0.01, segs=2)
  | add(cyl(0.03, 0.04, segs=6), at=[(-0.4,-0.2,1.0), (0.4,-0.2,1.0), (-0.4,0.2,1.0), (0.4,0.2,1.0)])
```

`marmor eval --strict --critique` reports both parts closed and no Z_FIGHT, GRAZING_GAP or PART_INTERSECTION. `thicken` tags the plate's faces `outer` (the new outside), `cavity` (the face on the hull) and `rim` (the edge band); bevel only `boundary(tag:outer)`, so the face on the hull stays the hull's. Seat bolts and other details in the plate, with their bottoms above the hull's surface (here the hull is at z 0.971 under the bolts and the bolt bottoms at 0.98), and union them into the plate.

## Dissolve and clean-up

These operations merge or split faces of a closed solid. Each one checks its result: it must be watertight, manifold, wound outward, free of zero-area faces and free of new self-intersections, or the call fails and the part is unchanged. Each adds a note such as `limited_dissolve: faces 7148->3468, verts 3570->3570`. Merged faces keep the tags, material and lineage of their largest source face; UVs survive only on faces that were not merged.

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `limited_dissolve(angle=5)` | Limited Dissolve | Blender's algorithm: the edges between faces whose normals differ by less than `angle` degrees (0–90) are dissolved cheapest first, each merged face's normal recomputed before the next; faces with a different material or tag set are never merged. Then each vertex left on two edges is removed, cheapest first, while its edges' turn times the angle between its two faces / 90 degrees stays under `angle`. `angle=0` joins only exactly coplanar faces, so the shape does not change (useful after booleans, `knife` or `imprint`). If that result would fold, the older region-growing merge runs instead (a region whose n-gon would fold is tried again at half the angle, down to 0). |
| `dissolve("sel")`, `dissolve(faces="sel")` | Dissolve Faces | Merges each connected group of selected faces into one face. |
| `dissolve(edges="sel")` | Dissolve Edges | Merges the two faces of each selected edge (chains merge whole groups), then removes edge ends left between only two faces. |
| `dissolve(verts="sel")` | Dissolve Vertices | Merges the faces around each selected vertex into one face; a vertex on only two faces is removed from both. |
| `make_planar(factor=1, iterations=10)` | Make Planar Faces | Moves each vertex towards the planes of its polygons (`factor` of the way per iteration). The note gives the largest off-plane distance before and after. |
| `split_nonplanar(angle=5)` | Split Non-Planar Faces | Splits faces whose triangles differ by more than `angle` degrees into those triangles. The shape does not change. |
| `split_concave()` | Split Concave Faces | Splits each concave face into convex pieces (its triangles with the unneeded diagonals removed). A bent face keeps its own triangles, so the shape does not change. |
| `delete_loose()` | Delete Loose | Removes vertices that no face uses (a closed solid has no loose edges or faces). |
| `dissolve_degenerate(dist=1e-4)` | Degenerate Dissolve | Merges vertices closer than `dist` and removes the faces and edges that collapse. Refused when that would break the solid. |

The merged faces of `dissolve` may be non-planar, as in Blender: dissolving a vertex on a 90° edge gives one bent face. A merge that would turn part of a face backwards is skipped and counted in the note (`2 of 5 left: would break the solid`). `dissolve` needs a selection that matches something; a selection that matches nothing is an error.

```text
clean = box(4, 2, 0.4) | cut(cyl(0.5, 1)) | limited_dissolve(0)
lowpoly = sphere(1, segs=48) | limited_dissolve(angle=10)
side = box(2, 2, 2) | knife(normal=(1,0,0), offset=0.3) | dissolve(edges="x>0.29 and x<0.31")
convex = extrude2d([(0,0),(2,0),(2,1),(1,1),(1,2),(0,2)], 0, 1) | split_concave()
```

## Edit-mode topology

Blender's loop tools and the other edit-mode topology operations (`marmor spec --topic topo`). An edge argument is an edge selector string (`"loop((1,0,0))"`, `"ring(top_rim)"`, `"x>0.4 and horizontal"`) or a point `(x, y, z)`, which picks the nearest edge. Every result is checked like the other edit tools: a solid must stay watertight, manifold and wound outward, an open surface must pass the surface checks, and slides that make the surface pass through itself are refused. Each call adds a note such as `loop_cut: 1 ring(s), 4 faces split, +12 verts`.

### Loop tools

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `loop_cut(edges, cuts=1, factor=0, even=false, flipped=false)` | Loop Cut and Slide | Adds `cuts` edge loops across the edge ring through each seed edge. The ring runs across quads; it closes when it comes back to the seed and stops at an n-gon (the n-gon gets the new points in its outline, as on a cylinder cap), a triangle or an open edge. `factor` (-1 to 1) slides the cuts toward the higher end of the seed edge in (x, y, z) order (positive) or its lower end. `even=true` puts each cut at the same distance along every ring edge (the distance it has on the seed edge), `flipped=true` measures that distance from the other side. No vertex moves, so the shape and volume do not change. |
| `subdivide_edge_ring(edges, cuts=10, interpolation="path", smoothness=1, profile="smooth", factor=0)` | Subdivide Edge Ring | Cuts only the quads whose two opposite edges are both selected (select a ring with `"ring((x,y,z))"`), with Blender's interpolation and numbers. `linear` spaces the new loops evenly along each edge. `path` (the default, as Blender: 10 cuts, smoothness 1) places them on a Bezier curve between the centres of the two loops (handles along the loop normals, `smoothness` long), keeping each loop's shape; `surface` runs a curve along each ring edge with handles along the surface (a capped cylinder pinches toward its caps: volume 2.42 at smoothness 1, as Blender). `factor` (Profile Factor) scales the loops away from the centre line (< 0 toward it) with the `profile` shape (`smooth`, `sphere`, `root`, `sharp`, `linear`, `inverse_square`): a cylinder with `interpolation="linear", factor=0.5` gets a middle loop 1.5 times as wide. Only faces that would be invalid are split into triangles. Scripts that used `smoothness=` for a bulge write `factor=` now (smoothness without `path` or `surface` is refused with that hint). |
| `spin(faces \| edges="sel", angle=90, steps=12, axis="z", center=(0,0,0), copies=false)` | Spin (with Duplicate) | Turns the selection about `axis` through `center` in `steps` steps (right-hand rule, as `screw` and `bmesh.ops.spin`; Blender's operator turns the other way, so its 90 is `angle=-90` here). A face region of a solid is extruded round the axis: the region moves to the end, walls join it to where it was, and the part stays one solid (vertices on the axis are shared; a full turn joins up). Boundary edges of a surface (`edges=`) sweep a sheet. `copies=true` (Duplicate) keeps rotated copies of whole shells instead, refused when they would overlap or share a wall. A path spins too: `[(1,0,0), (1,0,1)] \| spin(360, 8)` is a surface. A spin that turns into the part is refused (try the other direction). |
| `offset_edge_loops(edges, offset=0.5, even=false)` | Offset Edge Loops | Adds one loop on each side of each selected loop or path, `offset` of the way along the side edges (`even=true`: `offset` is a distance). A side whose faces are not quads, such as a cylinder cap beside its rim, is skipped and the note says so. |
| `edge_slide(edges, factor, even=false, flipped=false)` | Edge Slide | Moves the vertices of the selected loops or paths `factor` (-1 to 1, exclusive) of the way along the edges beside them. A positive factor slides toward the side that lies further along +X, +Y or +Z, whichever axis separates the two sides most. `even=true` moves every vertex the same distance (`|factor|` times the mean side-edge length), so the loop keeps the shape of the loop it started from; with `flipped=true` it takes the shape of the loop it slides toward. |
| `vert_slide(verts, factor, dir=(x,y,z), even=false)` | Vertex Slide | Moves each selected vertex `|factor|` of the way along its edge that points most along `dir` (a negative factor uses the edge pointing most against `dir`). `even=true` moves every vertex the same distance. |

Edge rings and loops follow quad topology (boolean results keep the operands' quads and n-gons, so rings run through pockets and holes). A region made of triangles (a `knife` or `imprint` result) has no rings; the tools refuse it and suggest `knife` / `imprint` to cut a line there, or `tris_to_quads()` to rebuild quads first.

```text
b = box(2, 2, 2) | loop_cut((1, 0, 0.9), cuts=2)
can = cyl(1, 2, segs=24) | loop_cut((1, 0, 0), factor=0.6)
panel = box(2, 2, 2) | loop_cut((1, 0, 0.9)) | offset_edge_loops("loop((1, 0, 0))", 0.1)
bulge = box(2, 2, 2) | subdivide_edge_ring("ring((1, 0, 1))", cuts=4, interpolation="linear", factor=0.6)
soft = cyl(1, 2, segs=16) | subdivide_edge_ring("ring((1, 0, 0))", cuts=3, interpolation="surface")
arm = box(2, 2, 2) | spin("right", angle=-90, steps=4, axis="y", center=(1, 0, 1))
```

### Open cut lines and grooves

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `imprint(lines, closed=false, dir="top", tag="score", through=false)` | Knife with an open path, Knife Project with an open line | Each polyline `[(x,y), ...]` (or a list of them), drawn in the view plane of `dir` like an `imprint` outline, is projected onto the part and cut into the faces seen from `dir` (`through=true`: every face under it, front and back). New points lie on the part's faces, so the shape and volume do not change. Faces left of the line (walking along it, seen from `dir`) get `<tag>_l`, faces right of it `<tag>_r`, so `edges="tag:score_l and tag:score_r"` selects the scored edges for `bevel`, `crease` or `groove`. A line that ends inside a face is linked to a corner of that face by one extra edge (Blender's knife does the same so the face stays one polygon); that link is in the selection too, and the note counts the links. A line that ends on a vertex joins it; one that ends on an edge stops on it. |
| `connect([(x,y,z), ...], tag="score")` | Connect Vertex Path, knife between picked points | Cuts face to face along a path of points on the surface. Each point moves onto the nearest point of the surface (a point more than 5% of the part's size away is refused); between two points the cut follows the surface, over edges and around corners. Tagged like open `imprint` lines. |
| `connect(verts="sel")` | Connect Vertex Pairs | Splits every face that holds two or more selected vertices that are not already neighbours, between consecutive selected vertices in face order (three selected corners of a hexagon cut out a triangle). A connection that would leave its face (a concave corner) is refused. |
| `groove(outline \| [paths] \| "edges", width, depth, profile="v", dir="top", closed=, tag="groove", edge_bevel=0, edge_segs=1)` | Knife plus extrude inward, a scored panel line | Cuts a channel `width` wide at the surface and `depth` deep. The path is a projected outline (as `imprint`), a list of them, or an edge selection of loops and paths (`"loop((x,y,z))"`, `"tag:score_l and tag:score_r"`). `closed=` is one flag for all outlines or a list with one per path; without it a two-point path is open and longer ones are closed. Open paths may run off the part. Projected paths are resampled where the surface curves away, so the groove follows a cylinder or a sphere; edge paths follow their vertex normals. Profiles: `v` (walls meeting at the bottom), `u` (round bottom), `square`. Corners are mitred, also sharp ones (down to about 25 degrees; sharper corners are refused). All paths of one call are cut in one boolean, so a grid of panel lines crosses cleanly and T-junctions meet. A later `groove` ignores the faces of earlier grooves when it projects its path and continues the surface across their gap, so it crosses an old groove at the old surface level. `edge_bevel=w` chamfers (`edge_segs=1`) or rounds (more segments) the two top edges so the line catches a highlight. Faces get `tag` and `groove_wall`, `groove_floor` (profile segments within 30 degrees of level) or `groove_bevel`, so `mat("dark", color=(0.1,0.1,0.1), faces="groove_floor")` darkens the floor. After the cut, the triangles the boolean left are merged back into the faces they came from (the note gives the face counts), and on a smooth-shaded part the faces around the groove keep the old shading (stored as custom normals). |

```text
panel = box(2, 2, 2) | imprint([(-2, 0.3), (2, 0.3)], closed=false)
slot = box(2, 2, 2) | imprint([(-0.5, 0), (0.5, 0)], closed=false, tag="slot")
path = box(2, 2, 2) | connect([(-0.5, 0, 1), (0.5, 0, 1), (1, 0, 0.5)])
diag = box(2, 2, 2) | connect(verts="nearest((1, 1, 1)) or nearest((-1, -1, 1))")
seam = box(2, 2, 2) | groove([(-1.5, 0), (1.5, 0)], 0.1, 0.05, closed=false)
ring = cyl(1, 2, segs=32) | loop_cut((1, 0, 0)) | groove("loop((1, 0.05, 0))", 0.1, 0.05, profile="u")
panels = sphere(1, segs=48) | groove([[(-0.6, 0.3*i - 0.3), (0.6, 0.3*i - 0.3)] for i in range(3)], 0.03, 0.015)
plate = box(2, 2, 0.4) | groove([[(-0.9, 0), (0.9, 0)], [(0, -0.9), (0, 0.9)]], 0.12, 0.06, profile="square", edge_bevel=0.02, edge_segs=3) | mat("dark", color=(0.1, 0.1, 0.1), faces="groove_floor")
```

### Split, join, fill and delete

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `split(faces)` | Split (Y) | The selected faces let go of the rest: vertices they share with unselected faces are duplicated. Nothing moves; the part becomes an open surface with two (or more) shells. |
| `rip(edges)`, `rip(verts="sel")`, `move=(dx,dy,dz)`, `fill=false`, `ends="blender"` | Rip (V), Rip + move, Rip Fill (Alt V) | Tears the part open along the selected edges (with `verts=`, the edges joining two selected vertices): the faces around each vertex of those edges split into fans across the torn edges, and every fan after the first gets its own copy of the vertex. As Blender, a tear that ends inside the part goes one edge further there (straight on at a vertex with four edges, at a vertex with three the edge on the moving side, half way round otherwise), so its end vertices split and the far ends of those edges stay joined; a closed ring of edges cuts the part in two. `move=` is Blender's drag after the rip: the side lying toward the offset (Blender: nearest the mouse) moves by it; without `move` the side of the first face of the first edge counts as that side. `fill=true` adds Blender's faces across the gap (quads along the tear, triangles where the two sides share a vertex; tag `rip_fill`) and needs `move=`; a rip filled shut stays a solid. `ends="joined"` is the rip before 2026-12-13: the tear stops at its ends, which stay joined, and a lone interior edge first gets a midpoint and opens there into a zero-width slit. A torn result is an open surface. |
| `separate("part", by="selection", faces="sel", prefix="name", keep=false)` | Separate > Selection (P); with `keep=true` Duplicate (Shift D) then Separate | Moves the selected faces to a new part `name` (default `<part>_sel`), in the part's group. Both parts are open surfaces unless the faces were whole shells. `keep=true` copies the faces and leaves the part as it was. |
| `a \| join(b, c, ...)`, `join(a, b, c, ...)`, `join([a, b, c])` | Join (Ctrl J) | One part holding every input's faces, with no boolean; materials and tags are kept and the inputs stay in the scene. Shells are kept only when they do not touch over an area: touching along an edge or at a point is fine, but parts that would share a wall (faces back to back) or overlap in volume are refused by name, with the ways out (`add` / the default weld, a gap, separate named parts or instances), so nothing z-fights. `join(..., overlap=true)` allows it on purpose: pieces of a trunk that slip into each other, or the finished levels of a model from a file. The same rule holds for `array(..., union=false)`, `mirror(..., union=false)`, `spin(copies=true)` and `box_trim` / `lasso_trim` with `mode="join"`. |
| `face_from("verts")` | Make Edge/Face (F) | Three or more vertices on a surface's open boundary make one face, as Blender: all of a boundary loop fills it; one run of neighbouring boundary vertices is closed by one new edge from its last vertex to its first; two runs are joined by two new edges. Two vertices split the face they share (as `connect(verts=)`); an edge between vertices with no common face would be a loose edge, which is a path here (`[(x1,y1,z1), (x2,y2,z2)]`). On a solid a new face would sit inside it (non-manifold) and is refused. |
| `rip_edge("verts", (dx,dy,dz))` | Rip Edge / Extend Vertices (Alt D) | As Blender: each selected vertex splits one of its edges at itself and the new vertex moves by the offset, with the rest of the selection. The edge is the vertex's one selected edge (a selected chain grows at its ends); with two or more selected edges the vertex is not split, only moved; with none, the edge pointing most along the offset (Blender: towards the mouse). Works on solids and surfaces. |
| `grid_fill(loops=[i] \| edges="sel", span=, offset=0)` | Grid Fill | Fills each chosen boundary loop with a grid of quads. A loop with an odd number of edges gets one triangle at the grid's first corner (the rest stay quads). `span` is the number of edges along the first side (default: the squarest grid), `offset` rotates the corner where the first side starts. Inner points come from a Coons patch over the four sides, so a bent rim gets a bent grid. New faces are tagged `fill`. |
| `fill(mode="beauty")` | Fill with Beauty | Triangulates each loop with the triangles that bend least against each other (then the smallest area), so a rim that is not flat gets a smooth cap. Loops of up to 400 edges. |
| `delete_edge_loop(edges)` | Delete Edge Loop | Dissolves the selected loops: the two faces on either side of each edge merge, and the loop's vertices that are left between two edges are removed. Same as `dissolve(edges="loop(...)")`. |
| `collapse(faces)`, `collapse(edges="sel")` | Collapse (Merge at Center of each island) | Each connected group of selected vertices merges into one at its centre. |
| `snap_to_symmetry(axis="x", direction="-x", threshold=0.05, factor=0.5)` | Snap to Symmetry | Pairs each vertex with its mirror partner within `threshold` and moves both to exact mirror positions; `direction` names the source side, `factor` 1 copies it, 0.5 meets halfway. Vertices that close to the plane move onto it. |
| `pivot("center_of_mass" \| "center_of_volume" \| "bounds")` | Set Origin > Origin to Center of Mass (Surface / Volume), Origin to Geometry (Bounds) | Puts the part's pivot at its area-weighted surface centroid, its volume centroid (an open surface falls back to the surface centroid) or its bounding-box centre (`"center"`). |

<!-- fragment: `scan` stands for an imported part -->

```text
lid_free = box(2, 2, 2) | split("top")
slit = grid(4, 4, 4, 4) | rip(verts="y>-0.01 and y<0.01 and x>-1.5 and x<1.5", ends="joined")
gap = grid(4, 4, 4, 4) | rip(verts="y>-0.01 and y<0.01 and x>-1.5 and x<1.5", move=(0, 0.2, 0), fill=true)
pair = box(1, 1, 1) | join(box(1, 1, 1) | move(3, 0, 0))
cap = cyl(1, 2, segs=24) | delete("top") | grid_fill(span=6)
dome = sphere(1, segs=16) | delete("z>0.75") | fill(mode="beauty")
open_corner = box(2, 2, 2) | delete(verts="nearest((1, 1, 1))")
plain = box(2, 2, 2) | loop_cut((1, 0, 0.9)) | delete_edge_loop("loop((1, 0, 0.5))")
even = scan | snap_to_symmetry("x", "-x", 0.01, 1)
body = box(2, 2, 2)
separate("body", by="selection", faces="top", prefix="lid")
```

### Trim tools

The sculpt Trim tools as one call each. The outline points are in the view plane of `dir` (as for knife project: `top` = +X right, +Y up). Difference and union are one exact boolean; the part must be a closed solid.

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `lasso_trim([(x,y), ...], mode="difference", dir="top", depth=)` | Lasso Trim (and Polyline Trim) | The outline extruded along `dir`: `difference` cuts it through the part (with `depth`, a pocket that deep from the part's front, the side `dir` points to); `union` adds it from the part's back to its front (with `depth`, standing that far proud of the front); `join` adds it as a separate shell, refused if it would touch the part over an area. |
| `box_trim((x0,y0), (x1,y1), mode=, dir=, depth=)` | Box Trim | `lasso_trim` with the rectangle between the two corners. |
| `line_project((x0,y0), (x1,y1), dir="top", flip=false)` | Line Project | Cuts along the plane through the line and `dir`, keeps the side left of the line (walking from the first point to the second, seen from `dir`; `flip=true` the right side) and caps the cut. |

```text
notch = box(2, 2, 2) | lasso_trim([(-0.5, -0.5), (0.5, -0.5), (0, 0.5)])
pocket = box(2, 2, 2) | box_trim((-0.5, -0.5), (0.5, 0.5), depth=0.5)
boss = box(2, 2, 2) | box_trim((-0.5, -0.5), (0.5, 0.5), mode="union", depth=0.5)
half = box(2, 2, 2) | line_project((-1, -1), (1, 1))
```

## Deformers and procedural textures

### Lists and conditions

As in Python, wherever a value is expected:

| Form | Example |
| --- | --- |
| `range` with 1 to 3 whole numbers | `[(i, 0) for i in range(0, 10, 2)]` |
| Over a list, taking its entries apart | `[(2*x, y) for x, y in points]` |
| Counted; two lists side by side; backwards | `for i, (x, y) in enumerate(points)`, `for p, r in zip(points, radii)`, `for p in reversed(points)` |
| Several loops, the last the fastest | `[(x, y) for x in range(4) for y in range(3)]` |
| Only some | `[(i, 0) for i in range(12) if i % 3 != 0]` |
| An entry, from the end when negative | `points[0]`, `points[-1]` |
| Without the first and the last; every other one; backwards | `points[1:-1]`, `points[::2]`, `points[::-1]` |
| Joined | `[(0,0), (1,0)] + arc`, `radii + [0.5]` |
| One of two | `0.4 if i % 2 == 0 else 0.6`, `bolt if n > 4 else rivet`, `displace(1, expr="0.05 if z > 0 else 0")` |

A comment starts with `#`, or with `//` where no number stands before it (`7 // 2` is a division).

Comparisons (`<`, `<=`, `>`, `>=`, `==`, `!=`, `and`, `or`, `not`) exist only after `if`. Everywhere else they are [selectors](#extended-selectors-faces-edges-and-vertices) and stand in quotes: `delete("z > 5")`. The branch that is not taken is not computed. `%` takes the sign of its second number, `//` rounds down, `**` is a power. A list comprehension makes at most 8,192 steps per script, one `range` at most 512.

### Random numbers and noise

Scalar functions usable anywhere a number is (sizes, `at=` lists, comprehensions, and the per-vertex expressions of `displace` / `set_position`). They are deterministic: the same arguments give the same bits on every platform, native and WASM (integer hashing; only `+ - * /`, `floor` and `sqrt` in floating point).

| Function | Result |
| --- | --- |
| `random(seed)` | Pseudo-random number in `[0, 1)`; `random()` = `random(0)`. Whole-number seeds `1` and `1.0` agree. (`random(sel, ratio, seed)` with a selection is still the [selector](#extended-selectors-faces-edges-and-vertices).) |
| `rand(lo, hi, seed=0)` | `lo + (hi - lo) * random(seed)`. |
| `noise(x, y, z, scale=1, octaves=1, roughness=0.5, seed=0)` | Perlin gradient noise in `0..1` (0.5 on average) at `(x, y, z) * scale`, fractal (fBm) over `octaves` (1–16) layers, each at twice the frequency and `roughness` times the amplitude. The point may also be one tuple: `noise((x, y, z))`. |
| `voronoi(x, y, z, scale=1, seed=0, feature="f1")` | Voronoi (Worley) cells, one jittered point per unit cell: `f1` distance to the nearest point (0 at the points, about 1 at most), `f2` to the second nearest, `edge` = `f2 - f1` (0 on the cell borders), `cell` a random `0..1` value per cell. |

```text
post = box(0.2, 0.2, 1)
inst(post, at=[(i * 0.4, 0, rand(-0.1, 0.1, i)) for i in range(8)], rot=[(0, 0, rand(0, 360, i + 100)) for i in range(8)])
cap = box(1, 1, 0.2 + 0.1 * noise(0.3, 0.7, 0, octaves=3))
```

### Options every deformer takes

| Option | Meaning |
| --- | --- |
| `sel="selector"` | Act on part of the mesh only: a vertex selection in the [selection language](#extended-selectors-faces-edges-and-vertices) (`"z>0.4"`, `"in_sphere((0,0,1), 0.5)"`; face words such as `"top"` take the vertices of those faces). Without it the whole part deforms. |
| `falloff=r`, `falloff_type=`, `connected=` | Proportional falloff around the selection, as in `transform`: vertices within `r` follow by the curve weight (`smooth`, `sphere`, `root`, `inverse_square`, `sharp`, `linear`, `constant`, `random`). Needs `sel=`. |
| `subdivs=n` | `0..=6` levels of flat `subdivide` first, so a coarse part has vertices to move (default 0: only the existing vertices move, as in Blender). |

Deformers move vertices only and keep every face as it is: a quad bent out of plane stays a quad (as in Blender), so `subsurf` afterwards gives the same mesh as Blender. Only a face that folds over or crosses itself is split into triangles of its old layout. Volumes, renders, exports and checks split a bent quad along its shorter diagonal (at the reflex corner if it is concave); `.step` export and booleans triangulate what they need. Simple Deform, `deform("curve")` and the 8-corner lattice cut a part into slices first only when it has no vertices between its ends along the axis (a bare primitive), or when `subdivs=` asks for it. A result with faces collapsed to zero area, a solid turned inside out, or a surface passing through itself is refused with a reason. Open surfaces are accepted and stay surfaces.

### Displace and per-vertex expressions

| Script | Blender equivalent | What it does |
| --- | --- | --- |
| `displace(strength=1, texture="none", direction="normal", midlevel=0.5, texture_coords="local", texture_object=)` | Displace modifier | Each vertex moves by `strength * (value - midlevel)` (clamped to +-10000, as Blender) along its vertex normal, `"custom_normal"` (the custom normals mixed onto the vertex, Blender's Custom Normal), `"x"` / `"y"` / `"z"` / `"-x"` ..., or a vector `(x, y, z)` (its length scales the move), or `"rgb_xyz"` (Blender's RGB to XYZ: the texture's red, green and blue move the vertex along X, Y and Z, each by `strength * (channel - midlevel)`, not clamped; an intensity texture or `expr=` moves it equally along all three; without a texture nothing moves, as in Blender). `value` is 1 without a texture (Blender's default: a uniform push of `strength * (1 - midlevel)`, so `displace(5, direction="z")` moves 2.5 at the default midlevel 0.5; `midlevel=0` moves all 5), else the texture's value at the vertex's texture coordinate: its position (`"local"` / `"global"`, the same here), relative to `texture_object=(pos, rot, scale)` (`"object"`), or its UV mapped to `-1..1` (`"uv"`). `space=` (Blender's direction space) changes nothing: parts have no object transform. Same vertices as Blender 5.1. |
| `texture=` | Blender's texture types | `blend`, `clouds`, `wood`, `marble`, `magic`, `stucci`, `musgrave`, `voronoi`, `distorted_noise`, with Blender's settings under their Python names (`noise_scale=0.25`, `noise_depth=`, `noise_basis=`, `turbulence=`, `intensity=`, `contrast=`, `wood_type=`, `musgrave_type=`, `octaves=`, ...; as Warp). `"noise"` is refused: Blender's Noise texture is random on every evaluation. |
| `texture="marmor_noise"` ... | Marmor's own textures | `marmor_noise` (Perlin, `octaves=1`, `roughness=0.5`), `marmor_clouds` (fBm, `octaves=4`), `marmor_voronoi` (`feature="f1"` / `"f2"` / `"edge"` / `"cell"`), `random` (white noise per vertex), `marmor_marble` (bands along `x+y+z` bent by noise), `marmor_wood` (rings about Z), `marmor_blend` (ramp from x=-1 to 1), sampled at `(p - c) * scale` (`scale=1`, `seed=0`), `c` = the part's bounding-box centre (`space="local"`: the pattern moves with the part) or the origin (`space="global"`). |
| `displace(strength, expr="...")` | Geometry Nodes Set Position with an offset along the normal | The value comes from a per-vertex expression; `midlevel` defaults to 0. Texture options are refused with `expr=`. |
| `set_position("(x, y, z + 0.2*sin(3*x))")` | Geometry Nodes Set Position | Each vertex goes to the point the expression gives. |
| `set_position(offset="(0, 0, 0.1*x*x)")` | Set Position with Offset | The point the expression gives is added to the position. |

A per-vertex expression is a quoted string of ordinary script maths, evaluated once per vertex with `x`, `y`, `z` (position), `nx`, `ny`, `nz` (unit vertex normal) and `index` (vertex number) bound, plus every script variable and `def` macro (`random`, `noise`, `voronoi`, `sin`, ...). The vertex variables shadow script variables of the same name only inside the expression. Quote a string inside the expression with the other quote character. The result must be a number (`displace`) or a point (`set_position`).

```text
land  = grid(8, 8, nx=100) | displace(1.2, "clouds", noise_scale=2.5, noise_depth=6, direction="z")
rock  = icosphere(1, subdivs=4) | displace(0.15, expr='noise(x, y, z, scale=3) - 0.5 + 0.3 * voronoi(x, y, z, feature="edge")')
dent  = box(1, 1, 1) | displace(-0.05, "marmor_noise", scale=4, subdivs=3, sel="top", falloff=0.3)
def bump(a, b) = 0.1 * sin(3 * a) * cos(3 * b)
wavy  = grid(2, 2, nx=24) | set_position("(x, y, bump(x, y))")
jitter = box(1, 1, 1) | subdivide(2) | set_position(offset="(rand(-0.02, 0.02, index), rand(-0.02, 0.02, index + 0.5), 0)")
```

### Lattices and Simple Deform options

| Script | Blender equivalent | What it does |
| --- | --- | --- |
| `deform("lattice", grid=(nu, nv, nw), offsets=[((i, j, k), (dx, dy, dz)), ...])` | Lattice object + Lattice modifier | A grid of `nu x nv x nw` points (1 to 64 per axis) spread evenly over `bounds=((x0, y0, z0), (x1, y1, z1))` (default: the part's bounding box). `offsets=` moves points by index (from 0; `i` along x); `points=[...]` gives all `nu*nv*nw` moved points instead (x fastest, then y, then z). Each vertex moves by the point offsets blended at its position with Blender's weights, so a lattice at rest changes nothing; a vertex outside the grid follows the nearest points on its edge, as in Blender. |
| `interp="bspline"` / `"catmull_rom"` / `"cardinal"` / `"linear"` | Interpolation type | `bspline` (default, as in Blender since 2026-12-11; it was `linear` before): uniform cubic B-spline, smooth and reaching two cells; it does not pass through the points (a 3x3x3 lattice's top-centre point raised 0.6 lifts the top-centre vertex 0.222, as in Blender). `catmull_rom` and `cardinal` (tension 0.71) pass through the points. `linear`: each point pulls within one cell (trilinear). |
| `deform("lattice", corners=[8 points])` | Lattice 2x2x2 | The original form: the part's bounding-box corners go to the 8 points (order `000, 100, 010, 110, 001, 101, 011, 111`); the part is first cut into 6 slices along Z. Same as `grid=(2, 2, 2), points=[...]` plus those slices. |
| `deform("bend" \| "twist" \| "taper" \| "stretch", axis, angle/factor)` | Simple Deform | Blender's formulas and numbers. The angle (`twist`, `bend`) or factor (`taper`, `stretch`) is spread over the part's length `L` along the deformed axis (the limited range with `limits=`), measured from the origin (`t` = coordinate along the axis): `twist` turns by `angle * t / L`; `taper` scales across by `1 + factor * t / L`; `stretch` scales along by `1 + factor / L` and across by `1 + (factor / L) * (t^2 - 1)`; `bend` makes an arc of radius `L / angle`. (Before 2026-12-11 taper and stretch did not divide by `L`: taper 0.5 on a 4-long column gave half-widths 0.20 / 0.25 / 0.30 instead of Blender's 0.15 / 0.20 / 0.25, and stretch 0.3 made it 1.3x longer instead of 1.075x.) A part with no vertices between its two ends along the axis (a bare primitive) is first cut into slices; `subdivs=` forces that; other parts keep their faces. |
| `deform("bend", axis=, along=)` | Bend, Axis | `axis=` is the axis the bend turns about, as Blender's Axis. The part bends along Z for an X or Y axis and along X for a Z axis, curving toward the third axis: a Z column bends toward +X with `axis="y"` and toward +Y with `axis="x"`; an X bar bends in the XY plane with `axis="z"`. `along=` picks the part's axis instead of Blender's choice (`axis="y", along="x"`: an X bar in the XZ plane), so every bar orientation and bend plane is reachable. `along=` alone is Marmor's original bend: before 2026-12-11 `axis=` meant the part's axis (turned about Y, or X for a part along Y), so an old `deform("bend", axis="z")` is now `deform("bend", along="z")` or `deform("bend", axis="y")`. |
| `limits=(lo, hi)` | Simple Deform, Limits | Deform only between those fractions (`0 <= lo < hi <= 1`) of the part along the axis; the rest follows rigidly (a bend continues straight along the bent end). The angle of `bend` and `twist` is spread over the limited range. |
| Defaults | Simple Deform defaults | Twist about X; `angle=45` for bend and twist, `factor=0.785398` (pi / 4) for taper and stretch, as Blender (one property in Blender: 45 degrees in radians). |
| `origin=(x, y, z)` | Origin object | Centre of the deformation (default: the part origin, Blender's object origin). `taper` scales 1 at the origin and `stretch` is measured from it. |
| `lock="x"` / `"xy"` | Lock X / Lock Y | Those coordinates (relative to the origin) are taken out before the deformation and added back after, as in Blender; the deform axis cannot be locked, and `bend` has no locks. |
| `sel=`, `falloff=` | Vertex group | As for every deformer ([above](#options-every-deformer-takes)). `subdivs=` keeps its Simple Deform meaning: slices along the axis (default automatic). |
| Positional arguments | | After the mode, a letter is the axis and a number is the amount (the angle for `bend` / `twist`, the factor for `taper` / `stretch`), in either order: `deform("stretch", 0.3, axis="z")` = `deform("stretch", "z", 0.3)`. A value given both by position and by keyword, or a third positional value, is refused with a message naming the keyword. The same holds for every deformer: no positional argument is dropped. |
| `deform("curve", path, axis="x")` | Curve modifier | Blender's Curve modifier with its defaults. The part's coordinate along `axis` (from the object origin, i.e. world 0) is the arc length from the path's start; the part keeps its length and is not stretched to the path. Past either end the part continues straight along the end direction. The other two coordinates are placed in the path's frame (Blender's minimum-twist frame, Z up for an X or Z axis). `axis=` is `"x"`, `"y"`, `"z"`, `"-x"`, `"-y"` or `"-z"` (negative axes run the part backwards along the path). Before 2026-12-12 the default axis was z and the part was stretched to the path's length; `fit=true` keeps that behaviour (axes x, y, z only). |
| `tilt=`, `radius=` | Point tilt, point radius | Degrees and scale, one number or one per path point (a list of another length is refused). Radius scales the part across the path (Blender's Curve Radius option, on by default). |
| `closed=` | Cyclic | A closed path wraps around (default: closed when the last point equals the first). |
| `bezier=[points], segs=12` | Bezier spline | Instead of `path=`: a Bezier spline given as `p0, h0, h1, p1, h1', h2, p2, ...` (3k+1 points for k cubic segments), evaluated with `segs` points per segment (Blender's Resolution); `tilt=` / `radius=` lists then give one value per Bezier point, linear across each segment, and the end directions come from the handles, as in Blender. |

```text
bump = box(2, 2, 2) | deform("lattice", grid=(3, 3, 3), offsets=[((1, 1, 2), (0, 0, 0.6))], interp="bspline", subdivs=3)
rail = box(3, 0.2, 0.2) | move(1.5, 0, 0) | subdivide(3) | deform("curve", path=[(0, 0, 0), (1, 0, 0), (2, 1, 0), (2, 2, 0)], tilt=[0, 0, 30, 30])
arm  = box(0.4, 0.4, 4) | deform("bend", "y", 90, limits=(0.5, 1))
bar  = box(4, 0.4, 0.4) | subdivide(2) | deform("bend", axis="z", angle=90)
leaf = box(1, 0.2, 2) | deform("twist", "z", 90, origin=(0, 0, -1))
fan  = box(1, 1, 2) | deform("taper", "z", factor=1, lock="x")
```

**One check for every vertex-moving op.** `deform` in every mode (the original `bend` / `twist` / `taper` / `stretch`, `curve` and the 8-corner `lattice` included), `cast`, `smooth_verts`, `shrinkwrap` and the deformers in this section run the same check on their result (`marmor_core::validity`). It refuses, naming the op and saying what to change: non-finite positions, faces collapsed to zero area, vertices that landed on one another, faces folded flat back onto a neighbour, a solid turned inside out or flattened, and a new self-intersection (`deform("bend"): the result passes through itself; use a smaller angle, or bend the part along its longer side (along=)`). Defects the input already had are not blamed on the op. Before this check the original `deform` modes, `deform("curve")`, the 8-corner lattice and `shrinkwrap` returned folded results without an error outside strict mode.

### Smoothing and mesh filters

| Script | Blender equivalent | What it does |
| --- | --- | --- |
| `smooth_verts(factor=0.5, iterations=1, sel=, falloff=, axes=)` | Smooth modifier with a vertex group, Smooth Vertices | As before, limited to the selection when `sel=` is given; `axes="xy"` smooths along those axes only (Blender's X / Y / Z). Each pass moves toward the average of the edge midpoints (the Smooth modifier's rule), so the edit-mode Smooth Vertices factor f is `factor=2f`. |
| `laplacian_smooth(lambda=0.01, iterations=1, lambda_border=0.01, normalized=true, preserve_volume=true, sel=, falloff=, axes=, method=)` | Smooth Laplacian (`axes=`: Blender's X / Y / Z, applied per iteration) | `method="edit"` is the edit-mode Vertex > Smooth Laplacian instead of the modifier (its defaults `lambda=1, lambda_border=0.00005`, no `normalized=` or `falloff=`, `sel=` is the selection; same vertices as Blender 5.1 within 1.2e-6). With `method="uniform"` each iteration solves the implicit step `(1 + l) p' - l * mean(p' of the neighbours) = p`, so large `lambda` stays stable. `lambda_border` is the step on open edges (default `lambda`). `preserve_volume` scales the moved vertices about their centre back to the old volume after each iteration, so a closed part rounds without shrinking. `lambda` is in neighbour-average units, not Blender's edge-length-weighted ones (Blender's default 0.01 is very weak here; use 0.3 to 2). The default (`method="blender"`, `normalized=true` or `false`) is Blender's Smooth Laplacian modifier exactly (MOD_laplaciansmooth.cc: cotangent weights normalised per vertex or divided by the ring area, Blender's lambda units with defaults `lambda=0.01, lambda_border=0.01`, the boundary umbrella operator, negative lambdas, `axes=`, Preserve Volume about the centroid; same vertices as Blender 5.1 within 1.3e-6). Preserve Volume is skipped on open surfaces, whose volume is not defined. |
| `corrective_smooth(rest, factor=0.5, iterations=5, scale=1, sel=, falloff=)` | Smooth Corrective (rest source: original coordinates) | Smooths the part and the rest shape the same way, then adds back the rest shape's detail over its smoothed version, turned into each vertex's local frame of the smoothed part. Removes creases and bulges a deformation left while keeping the original detail. `rest` is the part before the deformer: it must have the same vertices (faces split into triangles by the deformer are fine). `scale` multiplies the restored detail. |
| `inflate(d, sel=, falloff=)` | Sculpt Inflate filter | Moves each vertex `d` along its vertex normal. |
| `relax(iterations=1, factor=0.5, sel=, falloff=)` | Sculpt Relax filter | Moves each vertex `factor` of the way toward its neighbours' mean, keeping only the move in its tangent plane: the spacing evens out, the shape stays. |
| `sharpen(factor=0.5, iterations=1, sel=, falloff=)` | Sculpt Sharpen filter | Moves each vertex away from its neighbours' mean by `factor` of the distance: ridges and creases get sharper. |

```text
base  = box(2, 2, 2) | subdivide(3)
blob  = base | laplacian_smooth(1, 5)
dome  = base | smooth_verts(0.5, 5, sel="z>0.5")
bent  = base | deform("lattice", grid=(2, 2, 2), offsets=[((1, 1, 1), (0.4, 0, 0))])
fixed = bent | corrective_smooth(base, iterations=8)
puff  = base | inflate(0.1, sel="top", falloff=0.5)
```

### Warp and Wave

| Script | Blender equivalent | What it does |
| --- | --- | --- |
| `warp(from=(x, y, z), to=(x, y, z), radius=1, strength=1, falloff_type="smooth", rot=(rx, ry, rz), scale=1, sel=, subdivs=0)` | Warp (two empties) | The space around `from` is carried to `to`, rotated by `rot` (degrees) and scaled by `scale` (number or `(sx, sy, sz)`) about `from`; a vertex at distance `d` from `from` moves `strength * curve(1 - d / radius)` of the way. `falloff_type` is one of the falloff curves (`smooth`, `sphere`, `root`, `inverse_square`, `sharp`, `linear`, `constant`, `random`) or `"none"` (every vertex moves fully; `radius` is ignored). Warp's `falloff_type=` is its own; `sel=` limits it without proportional falloff. |
| `vertex_warp(angle=360, offset_angle=0, center=(0, 0, 0), view="top", min=, max=, sel=)` | Warp (edit-mode tool, `transform.vertex_warp`) | The selected vertices (all without `sel=`) bend round `center` (Blender's 3D cursor) by `angle` degrees in the plane of `view`: `top` (the default, Blender's identity view), `bottom`, `front`, `back`, `right`, `left`, or 3 rows `((x,y,z), (x,y,z), (x,y,z))` of a world-to-view rotation, rolled by `offset_angle` degrees. In view space about the centre, x from `min` to `max` turns into the angle; points beyond the range go straight on along the end direction, and view depth is kept. `min=` / `max=` default to the selection's x extent; given one, the other is Blender's -1 or 1. Same vertices as Blender 5.1. |
| `wave(time=0, height=0.5, width=1.5, narrowness=1.5, speed=0.25, axis="xy", start=(0, 0), falloff=0, normals=false, cyclic=true, time_offset=0, lifetime=0, damping=10, sel=, subdivs=0)` | Wave at a frame | Blender's Wave modifier with the same numbers (`time` is Blender's frame). The front leaves `start` at `speed` per time unit from `time_offset` on: rings for `axis="xy"`, straight fronts for `"x"` or `"y"`. A vertex at distance `d` with `a = d - (time - time_offset) * speed` inside `-width < a < width` rises by `height * (exp(-(narrowness * a)^2) - exp(-(narrowness * width)^2))` along +Z, or along its normal with `normals=true` (`normals="xz"` moves only those normal components, Blender's X/Y/Z toggles); everywhere else it stays put, so the surface is flat ahead of the front. `cyclic` repeats the ripple every `2 * width` behind the front. `lifetime=` > 0: after that many time units the height falls as `1 - sqrt(t / damping)` and is gone after `damping` more (Blender's Lifetime and Damping). `texture=` scales the height at each vertex by Blender's procedural texture (settings and `texture_coords=` as Displace). `falloff=r` fades it to nothing at distance `r` from the start. `sel=` limits it without proportional falloff (`falloff=` is the wave's own). Before 2026-12-12 the profile was scaled to reach exactly `height` at a crest (Blender's crest is `height * (1 - exp(-(narrowness * width)^2))`, 10% lower for `width=1`) and cyclic ripples also ran ahead of the front. |

```text
pulled = box(2, 2, 2) | subdivide(2) | warp(from=(0, 0, 1), to=(0, 0, 1.5), radius=1.5)
twist  = box(1, 1, 3) | subdivide(3) | warp(from=(0, 0, 1.5), to=(0, 0, 1.5), rot=(0, 0, 60), radius=2)
sea    = grid(8, 8, nx=80) | wave(time=3, height=0.2, width=1)
ripple = grid(8, 8, nx=80) | wave(0, 0.2, axis="x", start=(1, 0), falloff=4)
```

### Cage deforms and Laplacian deform

The deformed cage or target is the same part with its vertices moved (by `move`, `rot`, `transform`, `set_position`, `deform("lattice")`, another deformer with `subdivs=0`, ...): the vertex count must match (faces split into triangles by that edit are fine: only the vertex positions are read).

| Script | Blender equivalent | What it does |
| --- | --- | --- |
| `mesh_deform(cage, deformed, precision=5, dynamic=false, method="blender", sel=, falloff=, subdivs=0)` | Mesh Deform | Blender's Mesh Deform: the part is bound to `cage` by harmonic weights (Joshi et al. 2007) on a grid of `2^precision + 2` cells per side around the cage (Precision 2 to 10), and every vertex inside the cage moves by the weighted mean of the cage vertices' moves to `deformed`; vertices outside the cage stay. `dynamic=true` keeps the weights per grid cell and looks them up where the vertex is (Blender's Dynamic). `vgroup=` / `invert_vgroup=` scale the move. Work is limited to 60 million grid cells x cage vertices (lower `precision`). `method="mvc"`: Marmor's earlier mean value coordinates (Ju, Schaefer and Warren 2005; every vertex follows, inside or out; the cage must be a closed solid; 60 million vertex-triangle pairs). |
| `surface_deform(target, deformed, falloff=4, strength=1, sparse_bind=false, vgroup=, invert_vgroup=, sel=, subdivs=0, method="blender")` | Surface Deform | Blender's Surface Deform. Each vertex binds to the faces around the nearest vertex of `target` (Blender's angular and distance weights, `falloff` 2 to 16), then follows them onto `deformed`, which is `target` with its vertices moved (same faces). `strength` scales the move; `vgroup=` scales it per vertex (`invert_vgroup=true` inverts it) and, with `sparse_bind=true`, vertices of weight 0 are not bound. Blender's bind errors are refused: concave or overlapping target faces, edges with more than two faces. Works with open targets (a sheet, a body surface). `method="nearest"` is the older binding (nearest triangles blended by inverse distance, falloff 0 to 16, any copy with the same vertex count). `sel=` limits it. |
| `laplacian_deform(anchors=[("sel", (dx, dy, dz)), ("sel", (dx, dy, dz), (rx, ry, rz)), ...], repeat=1, method="blender", subdivs=0)` | Laplacian Deform | Blender's Laplacian Deform. The vertices of each anchor group (a selection string) are rotated about their median by `(rx, ry, rz)` degrees and moved by `(dx, dy, dz)`: those are the anchor targets. Every vertex is then solved, by least squares, to keep its cotangent Laplacian coordinate (the surface detail) while the anchors pull toward their targets with weight 1, so an anchor can end slightly off its target, as in Blender. `repeat` (alias `iterations`, 1 to 50, Blender's Repeat) turns each detail vector into its new local frame and solves again, keeping detail upright under large rotations. A later anchor wins on shared vertices; at least one vertex must stay free. `method="uniform"` is Marmor's earlier solver (uniform weights, anchors held exactly, `iterations` 1 to 20 with 1 meaning no re-orientation). |

```text
_cage  = box(3, 3, 3) | subdivide(1)
_up    = _cage | transform("z>1.4", move=(0, 0, 0.8))
bulge  = box(2, 2, 2) | subdivide(2) | mesh_deform(_cage, _up)
_sheet = grid(4, 4, nx=8)
_arch  = _sheet | set_position("(x, y, 0.3 - 0.1*x*x)")
rider  = box(1, 1, 0.2) | move(0, 0, 0.5) | surface_deform(_sheet, _arch, subdivs=1)
col    = box(1, 1, 4) | subdivide(3)
lean   = col | laplacian_deform([("z<-1.9", (0, 0, 0)), ("z>1.9", (1, 0, 0))], iterations=3)
turn   = col | laplacian_deform([("z<-1.9", (0, 0, 0)), ("z>1.9", (0, 0, 0), (0, 0, 90))])
```

## UV tools

UV operations write face-corner UV coordinates (exported as `TEXCOORD_0` in `.glb`, with further maps as `TEXCOORD_1`, ...) and never move a vertex. `marmor spec --topic uv` lists them. Marmor's UVs have their origin at the bottom left with V up, as in Blender: `.glb` writes every `TEXCOORD_n` as `(u, 1 - v)` (glTF's origin is the top left), so the maps import into Blender unchanged; `.obj` `vt` and the `.uv.svg` / `.uv.png` layouts keep the bottom-left origin. A part that went through a UV op (every face carries UVs) also writes `vt` to `.obj` (`f v/vt`); parts without one keep the plain `v` + `f` output.

### Seams

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `seam("edge selector")`, `seam(edges=)` | Mark Seam | Marks the selected edges as seams. The note gives the count marked and the part's total. |
| `clear_seam("sel")`, `clear_seam()` | Clear Seam | Clears the selected seams, or all of them. |
| `seams_from_islands(mark_seams=true, mark_sharp=false)` | Seams from Islands | Marks every edge on a border of the current UV islands (needs UVs). |
| `hide_seams(toward=(x,y,z))`, `hide_seams(expr="...")` | none | For teeth, horns, claws and hoses that get baked. `bake` and `game_ready` open every separate piece with one cut from end to end where nobody looks (on the side facing the point, or where the formula is near 1) and cut a closed foot off along its rim, on every level of detail. Pieces that do not open well that way (a body with limbs) are laid out as before. Stored as the vertex group `hidden_seam`. |

Seams are stored on the part. Operations that keep the topology (moves, rotations, `transform`, `mat`, `smooth`, UV operations) keep them. After an operation that changes the topology (a boolean, `bevel`, `subdivide`, ...) an edge keeps the mark when both its ends lie on one old seam edge, so a seam split in two keeps its mark on both halves; seams on edges that were removed are lost, with a note when none survive.

### Unwrap

`unwrap()` has two forms:

- `unwrap(angle=45, margin=0.01)` on a part without seams is the automatic unwrap: charts split by angle, LSCM, MaxRects packing. Existing scripts get exactly the same UVs as before. Blender has no such form: its Unwrap of a closed part without seams lays the whole surface out as one overlapping island, so this form and its defaults are Marmor's own.
- Any other option, or seams on the part, gives the island unwrap (Blender's Unwrap, with Blender's defaults): `unwrap(method="conformal", seams=, angle=, fill_holes=false, aspect=1, correct_aspect=true, faces=, iterations=10, weights=, weight_factor=1, no_flip=false, margin=0.001, margin_method="scaled", rotate=true, rotate_method="any", shape="aabb")`. Blender packs the unwrapped islands by their bounding boxes with any rotation; `shape=` and `rotate_method=` are Marmor additions. An island that cannot be laid flat without a cut gets a note naming it: a closed band (`cyl | seam("sharp") | unwrap()`: the side between the two cut rims; add a seam along its side) or an island with a handle. A hole in a flat face is not a band.

| Option | Meaning |
| --- | --- |
| `method` | `"conformal"` (default, as in Blender: LSCM), `"angle"` (Blender's Angle Based: corner angles are optimised first, then the island is laid out from them), `"minimum_stretch"` (LSCM, then As-Rigid-As-Possible relaxation for `iterations` steps that never flips a triangle). |
| `seams="edge sel"` | Extra seams for this call only (not stored). |
| `angle=deg` | Also split islands where the surface turns by more than `angle`. |
| `fill_holes` | Close inner holes of an island while solving so they keep their shape (default off, as in Blender). |
| `aspect`, `correct_aspect` | Texture width / height; islands are squeezed in U by `1/aspect` so texels stay square. |
| `faces="sel"` | Unwrap only these faces; the other faces keep their UVs (the new islands are packed on their own, as in Blender). |
| `weights="vertex group"`, `weight_factor=1` | Blender's importance weights of Minimum Stretch (Use Weights, Weight Group, Weight Factor): a triangle whose corners have mean weight `m` aims at `(1 + |k|)^(sign(k) (2m - 1))` times its true size (k = `weight_factor`; SLIM's per-face weight, here applied to the relaxation), so heavily weighted areas get more UV space. Vertices outside the group count as 0. Other methods ignore it, as in Blender. |
| `no_flip` | Accepted for Blender scripts; in Blender it only acts on a SLIM unwrap with three or more pinned UVs, which Marmor's unwrap does not have, so it changes nothing (the relaxation never flips a triangle anyway). |
| `use_subsurf_data` | Not available: it needs a live Subdivision Surface modifier first in the stack; Marmor applies `subsurf`, so unwrap the subdivided part instead (`use_subsurf_data=true` is an error). |
| packing options | As for `pack_islands`. |

Islands are the faces joined across edges that are not seams. A vertex on a seam that does not cut its island apart (a slit, or the side seam of a cylinder) is split in UV space. An island that no seam opens (a closed box without seams) is split by angle automatically and the note says so. Each island is scaled to its true 3D size before packing, so texel density is even. The note reports the islands, the share of the unit square used, the mean corner-angle error, the area error and the flipped triangles: `unwrap[conformal]: islands=3 util=47.7% angle_err=0.00deg area_err=0.000 flipped=0`.

### Packing and island tools

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `pack_islands(margin=0.001, rotate=true, rotate_method="any", shape="concave", margin_method="scaled", scale=true, merge_overlap=false, pin=false, pin_method="locked", udim_source="closest_udim", region=, faces=)` | Pack Islands | Repacks the existing UV islands without overlap. `shape`: `"concave"` (exact shape), `"convex"` (convex hull) or `"aabb"` (bounding box). `rotate_method`: `"any"` (smallest bounding rectangle, then quarter turns), `"cardinal"` (quarter turns), `"axis_aligned"` (smallest bounding rectangle, horizontal or vertical), `"axis_aligned_x"` / `"axis_aligned_y"` (smallest bounding rectangle, lying wider than tall / standing taller than wide). The margin goes on every side of each island, as in Blender: islands end up `2 x margin` apart and `margin` in from the tile edge. `margin_method`: `"scaled"` (default, as in Blender: `margin x 0.1 x` the sum of `sqrt(width x height)` of the island bounds, in current units), `"add"` (in the islands' current UV units), `"fraction"` (in the final `[0,1]` space). Islands are placed by a port of Blender's packer (`uv_pack.cc`): the same positions, rotations and scale as Blender for the same UVs. `scale=false` keeps the islands' size (as in Blender, islands that do not fit run past the tile). `merge_overlap=true` packs islands whose UV triangles overlap (touching does not count) together as one rigid group. `pin=true`: islands holding a pinned UV corner (`uv_pin`) follow `pin_method`: `"locked"` (stay exactly in place; the others pack around them), `"scale"` (keep their size), `"rotation"` (keep their orientation), `"rotation_scale"` (move only). `udim_source`: `"closest_udim"` (the unit tile holding the centre of the islands' bounds, Blender's default), `"original_aabb"` (the islands' own bounding box) or `"custom_region"` with `region=((u0,v0),(u1,v1))`; a non-square region is packed at its height with its width as the bin's width, so islands keep their proportions. Blender's `"active_udim"` needs the image editor's active tile and is refused. `faces=` packs only the islands touching those faces. |
| `average_island_scale(scale_uv=false, shear=false, faces=)` | Average Islands Scale | Optionally straightens each island first (Blender's formulas, up to 10 rounds of `u' = s u + c v, v' = v / s`: `shear=true` sets `c` to the area-weighted mean cosine between the surface directions of U and V, clamped to ±0.5; `scale_uv=true` sets `s = sqrt(sum |dP/du| A / sum |dP/dv| A)`), then scales each island about its bounding-box centre so all islands have the same UV area per surface area; the total UV area is kept and each island keeps its bounding-box centre. Matches Blender 5.1 within 1.3e-6 per corner with every option. |
| `minimize_stretch(iterations=0, fill_holes=true, blend=0, faces=)` | Minimize Stretch | Blender's defaults: run from a script, 0 iterations leaves the UVs as they are (0 means "until stopped" only interactively), so pass `iterations=` (10 was Marmor's earlier default). Relaxes each island towards its 3D shape (inner holes closed by virtual fans while solving with `fill_holes=true`), puts it back at its UV centre and area, then mixes `blend * old + (1 - blend) * relaxed` (Blender's Blend). The note gives the mean angle error before and after. Blender's relaxation moves vertices in random directions, so only `blend=1` (old UVs, matched within 6e-8) is comparable corner by corner. |
| `uv_map("name")` | UV Maps list | Makes the named UV map active, adding it as a copy of the active map when new (Blender calls the first map `UVMap`; up to 8 maps). UV operations write the active map. `.glb` writes every map in list order as `TEXCOORD_0`, `TEXCOORD_1`, ... whichever is active. |
| export to `name.uv.svg` / `name.uv.png` / `name.uv.eps` | Export UV Layout | Draws the active map's faces (grey fill at 25% opacity, edges in black) in the unit square, V up, 1024 px square (transparent PNG background; EPS has no transparency, so its fill is the matching grey). Blender's Size and Fill Opacity go in dash-separated tokens after `.uv`: `WxH` (or `N` for a square, 16..8192) and `oF` (0..1), e.g. `part.uv-2048x1024-o0.5.png`. Any export path of that form (CLI `--out`, MCP `export` / `eval(out=)`) writes the layout of the part; with `--scene` / `scene: true` every part is overlaid. Every face is drawn and the part is already evaluated (Blender's `export_all` and `modified`). Blender's Export Tiles is a token too: `udim` writes one file per UDIM tile the map touches (`part.uv-udim.1001.png`, `.1002`, `.1011`, ...) and `uvtile` names them `part.uv-uvtile.u1_v1.png`, `.u2_v1`, ...; each file draws the map moved into that tile. As in Blender, a tile is exported when a face corner lies in it (a corner on a tile's right or upper edge counts for the tile below it) and tiles below u or v = 0 are skipped. A part without UVs, or with no UVs at u, v >= 0 when tiles are asked for, is an error. |

```text
can = cyl(1, 2, 32) | seam("top_rim or bottom_rim") | seam("nearest((1,0,0))") | unwrap() | minimize_stretch(iterations=10)
tight = can | pack_islands(margin=0.005, shape="concave") | average_island_scale()
```

### UV editor tools

Blender's UV editor and mesh UV operators as script calls. Each works on the active UV map of the selected faces (`faces="sel"`; all faces without it) and never moves a vertex. An island is a set of faces joined across edges whose UVs agree, the same islands Blender finds; islands come in order of their smallest face index.

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `uv_reset(faces=)` | Reset (`uv.reset`) | Each face fills the unit square on its own: a quad (0,0) (1,0) (1,1) (0,1), a triangle (0,0) (1,0) (1,1), an n-gon the circle of radius 0.5 round (0.5, 0.5). Faces without UVs get them. |
| `uvs_rotate(ccw=false, faces=)`, `uvs_reverse(faces=)` | Rotate UVs, Reverse UVs (`mesh.uvs_rotate`, `mesh.uvs_reverse`) | Moves the UVs one corner along each face (clockwise: corner k takes the UV of corner k-1), or reverses their order. |
| `uv_map_remove("name")` | Remove UV Map (`mesh.uv_texture_remove`) | Removes the named map (no name: the active one). When the active map goes, the one before it becomes active; removing the last map leaves the part without UVs. |
| `align_rotation("auto"\|"edge"\|"geometry", axis="x", edges=, correct_aspect=false, aspect=1, faces=)` | Align Rotation | Turns each island about the centre of its UV bounds, as Blender's script does: `auto` lines its UV edges up with U and V (mean of four times each edge angle), `edge` lines the selected edges (`edges=`) up with V, `geometry` makes the model's `axis` run along V. |
| `uv_randomize(seed=0, loc=(u,v), rot=deg, scale=(su,sv), scale_even=false, faces=)` | Randomize Transform | Each island gets a random offset, rotation and scale about its bounds centre, drawn exactly as Blender's script draws them (Python's Mersenne Twister seeded with seed plus the island's smallest face index), so a seed gives the same layout as in Blender. A part left out (no `loc=`) is off, as Blender's Use Location. |
| `uv_align("auto"\|"x"\|"y"\|"straighten"\|"straighten_x"\|"straighten_y", position="mean"\|"min"\|"max", faces=)` | Align (`uv.align`) | `x` gives every selected UV the same U (their mean, minimum or maximum: Blender's Position Mode), `y` the same V, `auto` picks by the selection's bounds as Blender does. The straighten modes line each island's selected UVs up between its two end points. |
| `uv_weld(faces=)` | Weld | Every selected UV moves to the centre of their bounds. |
| `uv_merge(threshold=0.02, unselected=false, shared_vertex=false, faces=)` | Merge by Distance (`uv.remove_doubles`) | Selected UVs closer than `threshold` merge at their mean; `unselected=true` snaps each selected UV to the nearest unselected one closer than `threshold`; `shared_vertex=true` only merges the UVs of one mesh vertex (Blender's loop: the UV nearest their mean is the reference). |
| `uv_snap(pixels=(w,h) \| to=(u,v) \| offset_to=(u,v) \| adjacent=true, faces=)` | Snap Selected | To the pixel grid of a `w` x `h` image (`round(u w) / w`), every UV to one point (to Cursor), the selection moved so its median lands on the point (to Cursor (Offset)), or each UV to the mean of the unselected UVs at the same mesh vertex (to Adjacent Unselected). |
| `uv_pin("face sel" \| verts="vertex sel", clear=false, invert=false)` | Pin / Unpin | Pins the UV corners of the faces, or every corner at the vertices. `unwrap` keeps pinned UVs where they are (see below), `minimize_stretch` does not move them, `pack_islands(pin=true)` honours them. |
| `copy_mirrored_faces(direction="positive"\|"negative", precision=3, faces=)` | Copy Mirrored UV Coordinates | Faces mirrored across X (vertex positions rounded to `precision` decimals) take the UVs of their mirror face, flipped as `u -> 1 - u`; `positive` writes the +X side. A port of Blender's script. |
| `arrange_islands(axis="y", align="min"\|"max"\|"center"\|"none", order="large_to_small"\|"small_to_large"\|"fixed", margin=0.05, start="bounds"\|"tile"\|(u,v)\|((u0,v0),(u1,v1)), faces=)` | Arrange / Align Islands | The selected islands in a column (`y`) or row (`x`), each `margin` after the last, ordered by bounding-box area or kept in place order, lined up across at the minimum, centre or maximum. `start`: the selection's bounds (Bounding Box), the unit tile (UV Grid / Active UDIM), a point (2D Cursor) or a region. |
| `uv_stitch(mode="vertex"\|"edge", snap_islands=true, midpoint=false, static_island=0, limit=, clear_seams=true, faces=)` | Stitch | Blender's Stitch on the UVs of the selected faces. Vertex mode (Blender's default): each UV that meets a UV of the static island at the same mesh vertex moves onto it (or to the midpoint); UVs of two other islands stay apart. Edge mode: whole edges, each edge whose two faces lie on different islands with the static island on one side. `snap_islands` first turns each moved island about the median of its stitched UVs by Blender's averaged angle (from fully stitched edges, else from the island outlines at the stitched vertices) and moves it by the mean offset; `static_island` counts the stitchable islands in island order. Seams of the stitched edges are cleared. Matches Blender 5.1 per corner within 2e-6 in both modes, with and without snapping and midpoint. |
| `uv_rip("face sel", offset=(du,dv))` | Rip + move (Rip Move) | The selected faces' UVs are torn from the faces around them and moved by `offset` (Blender moves them with the mouse, so `offset` is required); the other faces keep theirs. The note counts the vertices where the UVs were shared. |
| `uv_transform(rotate=deg, mirror="x"\|"y"\|"xy", scale=(su,sv), offset=(du,dv), pivot="islands"\|"bounds"\|"median"\|(u,v), faces=)` | Rotate / Mirror / Scale / Move in the UV editor | Mirrors, scales and rotates (counter-clockwise) the selected islands about the pivot (each island's bounds centre with `"islands"`, Blender's Individual Origins), then moves them. |
| `uv_overlap(faces=)` | Select Overlap | A query: the faces whose UV triangles overlap another face's (touching does not count) and the island pairs they join, in the note. The UVs are unchanged. |
| `seams_from_islands(mark_seams=true, mark_sharp=false)` | Seams from Islands | See Seams above. |

`unwrap` with pinned UVs works as Blender's: an island with two or more pinned UV vertices is solved with them locked where they are and is not rescaled (when the fully pinned triangles run clockwise the island is solved mirrored, as Blender's flip); an island with one pin is solved freely, scaled back to the UV area it had and moved so the pin is where it was; islands with pins are left out of the packing.

### Projections

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `uv_project("cube", scale=, center=, faces=)` | Cube Projection | Each face drops the axis its normal is closest to; `uv = 0.5 + (p - centre) / scale` on the other two (Blender's Cube Size is `scale`; without it, the largest side of the faces' bounding box, as Blender sets it when Cube Size is not given). Opposite sides share their axes, so one of each pair is mirrored (`flipped=3 face(s)` on a box), the same faces as in Blender. |
| `uv_project("cylinder", scale=1, pole="pinch", direction="equator", align="zx", seam=false)` | Cylinder Projection | Blender's `map_to_tube` about the pole axis (see `direction`) through the centre: `u = atan2(x, -y) / 2pi` (into 0..1), `v = (h / scale + 1) / 2` with `h` the height along the axis (`scale` or `radius` = Radius). Faces across the back seam are kept whole with Blender's `uv_map_mirror` rule (u is taken into 0..1, then corners more than half a turn left of the face's rightmost corner move one turn right if they lie left of the middle of its span), so a sphere's seam column ends at u = 1; corners on the axis take `u = 0.5` (`pinch`) or the mean u of their regular neighbours (`fan`). |
| `uv_project("sphere", pole=, direction="equator", align=, seam=)` | Sphere Projection | `u` as for the cylinder, `v = atan2(r_xy, -h) / pi`; corners within a quarter texel of the axis are poles. |
| `direction`, `align`, `seam` (cylinder, sphere) | Direction, Align, Preserve Seams | `direction="equator"` (default, Blender's View on Equator: the `view=` frame looks at the equator, so the pole is the view's up axis), `"poles"` (View on Poles: the view looks down the pole) or `"object"` (Blender's Align to Object; the pole is `axis`, default Z; giving `axis=` or `dir=` without `direction=` means `"object"`). A script has no 3D view, so without `view=` Marmor uses Blender's Front view (numpad 1): looking along +Y, +X to the right, +Z up. With View on Equator the pole is then +Z and u runs from the back (+Y side, u = 0 / 1) round through -X, the front (-Y, u = 0.5) and +X, as Blender gives from the Front view. `align="zx"` puts u = 0 towards X, `"zy"` towards Y (Polar ZX / ZY). `seam=true` floods the projection across faces, stopping at seams, so each seam-bounded island stays continuous in u and islands follow each other one unit apart (Blender's Preserve Seams). All combinations match Blender 5.1 within 6.8e-7 per corner. |
| `uv_project("view", dir=\|view="front"\|(x,y,z), scale=)` | Project from View | Projects along `dir` (a named view as in the renderer, or the direction towards the viewer; default the Front view, as above); the largest extent spans the square unless `scale=` (world units per UV unit) is given. `orthographic=true` gives Blender's orthographic result instead: the view's right and up coordinates as they are, not centred or scaled. |
| `uv_along(LIMBS, size=1, map=, faces=)` | - | For textures that repeat on trunks, branches, tails and hoses: U runs round the nearest limb in whole repeats, so it closes without a seam, V along it. `LIMBS` has the rows of `along()`: `(x0,y0,z0, x1,y1,z1[, r0,r1[, way0,way1]])`; rows that meet are one limb. One repeat is about `size` long. `map="detail"` writes a second UV map (`TEXCOORD_1`) and leaves the first as it is |
| `detail_layer(color=, normal=, surface=, over="all", strength=1, patch=, ragged=0.2, lift=0.01, material=)` | - | Lays small repeating pictures on the second UV map over the baked textures in photos (`--mode photo`), as the engine's detail maps do. `color` is a factor, 0.5 = unchanged; `surface` has shade in red, a roughness factor in green (0.5 = unchanged) and height in blue. `over="green"` lays it only where the baked colour is greener than red (moss), `"not_green"` only elsewhere. No file carries the layer: the engine lays the pictures itself. `patch="#RRGGBB"` lets the layer lie on top in this colour, like moss or snow: a sharp edge that the height picture makes `ragged`, a raised rim (`lift`, as a share of one repeat) and a thin shadow beside it |
| `uv_project("view", camera=((x,y,z), (rx,ry,rz)), fov=39.6, ortho_scale=, shift=(0,0), camera_bounds=true, resolution=(1920,1080))` | Project from View through the camera | Blender's camera projection: a camera at the position with the rotation (XYZ Euler, looking down its local -Z); perspective with the horizontal `fov` (39.6 = Blender's 50 mm lens on a 36 mm sensor) or orthographic with `ortho_scale` (frame width); `shift` as the lens shift; `camera_bounds` maps the frame of a `resolution` render onto the unit square (off: a square frame). `correct_aspect` defaults off with a camera, as in Blender. Matches Blender 5.1 within 6.7e-7 per corner (measured through the UV Project modifier, which uses the same camera code). |
| common options | | `center=(x,y,z)` (default: bounding-box centre of the faces), `aspect=` (texture width / height; Blender's Correct Aspect: a wide texture squeezes u about 0.5, a tall one v), then `scale_to_bounds=true` (fit the result into [0,1]; a flat extent maps to 0, as in Blender) or `clip_to_bounds=true` (clamp into [0,1]), `faces="sel"`. |
| `uv_project(projectors=[...], fov=, aspect=(x,y), scale=(u,v), size=, faces=)` | UV Project modifier | Up to 10 projectors, mixed freely: a named view or a direction `(x,y,z)` (orthographic through the part centre, `size` world units across), an object `((x,y,z), (rx,ry,rz))` or `((x,y,z), (rx,ry,rz), s)` looking down its local -Z (Blender's empty: `size * s` units across, default `size=2`; `size="extent"` fits the part), or a camera `((x,y,z), (rx,ry,rz), kind, value[, (shift_x, shift_y)])` with kind `"persp"` (value = horizontal field of view in degrees; Blender's 50 mm lens is `39.5978`), `"ortho"` (value = Orthographic Scale) or `"pano"` (value = Orthographic Scale; u is the angle around the camera, v the height over the scale, as Blender's panoramic UV Project). `aspect` and `scale` change cameras only, as in Blender (Aspect X >= Y shortens the height by Y / X; Scale enlarges the view plane); `fov=` makes every `((pos), (rot))` a perspective camera. Each face takes the projector whose +Z axis its normal faces most, as in Blender. Measured against Blender 5.1 within 3.6e-7 (empties, scaled empty, mixed cameras and empties, perspective, orthographic and panoramic cameras with shift, aspect and scale). |
| `uv_warp(offset=(u,v), scale=(u,v), rotate=deg, center=(0.5,0.5), from=, to=, axis_u="x", axis_v="y", vgroup=, faces=)` | UV Warp modifier | Changes the existing UVs: the transform from `from` to `to` (each `((x,y,z), (rx,ry,rz)[, scale])`) restricted to the `axis_u` / `axis_v` axes, in Blender's order: the UVs are offset, rotated and scaled about `center`, then the object transform is applied about `center` (so `offset` is rotated and scaled too). `vgroup=` / `invert_vgroup=` move each corner its vertex's weight of the way (Blender's Vertex Group). Same UVs as Blender 5.1 within 1e-6. |

### Smart project, lightmap pack, follow active quads

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `smart_project(angle=66, margin=0, margin_method="scaled", rotate_method="axis_aligned_y", area_weight=0, aspect=1, scale_to_bounds=false, faces=)` | Smart UV Project | Groups face normals into projection directions with Blender's search (seed with the largest face, gather the faces within half of `angle`, average them, weighted by face area as much as `area_weight` says, then reseed with the face farthest from every direction so far, until each face is within `angle` of one), gives each face its closest direction, projects each face flat along its direction, splits the result into connected islands and packs them (`margin_method` and `rotate_method` as for `pack_islands`; `rotate_method` is `"axis_aligned_y"` (default), `"axis_aligned_x"`, `"axis_aligned"` or `"any"`, as in Blender). The faces go into the same islands as in Blender 5.1 and each island has Blender's shape (within 1.3e-6 of the island size after moving and scaling, box); the packed layout is Marmor's. The note gives the directions, islands and mean angle error. |
| `lightmap_pack(margin=0.1, quality=12, map="name", faces=)` | Lightmap Pack | Blender's Lightmap Pack: every face its own box, sized in powers of two of the largest face, two similar triangles per box, n-gons fitted to their smallest bounding box, packed by Blender's box packer and stretched to the square on each axis (the same UVs as Blender for the same mesh). `margin` is Blender's Margin (0.001..1): each face is inset by `1 / int(100 / margin)` of the square on every side (single precision, so 1/999 for the default 0.1). `map=` first selects or adds that UV map (Blender's "New UV Map"), so the other maps keep their UVs. |
| `follow_active_quads("active face selector", mode="length_average", faces=)` | Follow Active Quads | Lays the quads connected to the active quad out as a grid that continues its UVs (made from its edge lengths when it has none). `length_average` uses the average length of each edge ring, `length` each edge's own length, `even` equal steps. Non-quads are skipped. |
| `uv_rectify(region=((u0,v0),(u1,v1)), up="z", faces=)`, `uv_rectify(margin=0.004, up="z", faces=)` | (Marmor's own) | Tailored parts: each piece that is one grid of quads (a sleeve, a trouser leg, a strap) becomes a straight rectangle. Rows and columns take the mean real length of their edges, and v runs towards `up`. A piece ends at the seams, or at the borders of its UV islands when the part has no seams. `region=` stretches one piece (choose it with `faces=`) into those bounds; without it the pieces are packed at one scale, `margin=` apart. A piece that closes on itself, or has a point inside where three or five quads meet, is an error that says where. |

```text
crate = box(1, 1, 1) | uv_project("cube", scale=1)
label = cyl(0.5, 1.2, 48) | uv_project("cylinder", scale=0.6) | uv_warp(scale=(2, 1))
room  = box(4, 3, 2.5) | smart_project(66, margin=0.01) | lightmap_pack(map="lightmap", margin=0.5)
```

### Ready-made values: `mat(preset=)`

```text
ring = torus(0.01, 0.0012) | mat("ring", preset="gold", roughness=0.25)
gem  = sphere(0.004, at=(0, 0, 0.012)) | mat("stone", preset="ruby")
```

`preset=` fills in the plain values of a material: colour, metallic, roughness, transmission, `ior`, clear coat, sheen. No UVs and no `bake()` are needed. It takes every name of the [material catalogue](materials.md) and five gems: `ruby`, `emerald`, `sapphire`, `amethyst`, `diamond`. Every other argument of the call replaces that one value and leaves the rest as it is. An image in the call (`color_map=`, `roughness_map=`, ...) replaces the preset's value too.

A preset has no painted layers. Wood grain, worn edges, rust and dirt exist only as images, so they need `smart_mat("painted_steel")` and a `bake()`; the report says so for a material that depends on them. Look at the result with `--view iso+photo`: the plain preview shows neither reflections nor clear coat.

## Image textures

`mat` takes PNG or baseline JPEG images (up to 8192 px a side) next to its scalar values:

```text
crate = box(1, 1, 1)
  | mat("steel", color_map="steel.png", normal_map="steel_n.png", roughness_map="steel_r.png", ao_map="steel_ao.png", uv_scale=2)
```

| Argument | Image | Colour space |
|---|---|---|
| `color_map=` | Base colour; its alpha is opacity | sRGB |
| `opacity_map=` | Red channel, multiplied into the base colour's alpha | linear |
| `metallic_map=`, `roughness_map=`, `ao_map=` | Red channel of each | linear |
| `orm_map=` | AO, roughness and metallic in red, green and blue; replaces the three above | linear |
| `normal_map=` (or `normal=`) | Tangent-space normals, OpenGL style (green up); `normal_format="directx"` flips a green-down map | linear |
| `emissive_map=` | Emission colour | sRGB |
| `clearcoat_map=` | Red channel, times `clearcoat=` | linear |

- **Scalars multiply images**, as in glTF. A scalar you leave out does not change its image: `color`, `metallic`, `roughness` and `emissive` then default to 1 instead of their usual values.
- **Strength:** `normal_strength=1`, `ao_strength=1`, `clearcoat=0` (1 with a `clearcoat_map`), `clearcoat_roughness=0`.
- **Light effects**, each a glTF extension that engines read and the [photo preview](#photographs) draws; images reach the file with a `bake()`:

| Argument | What it is for |
|---|---|
| `clearcoat=0..1`, `clearcoat_roughness=0` | Varnish, car paint, wet stone |
| `sheen=colour`, `sheen_roughness=0.4` | The soft light rim of velvet, wool and dusty things |
| `anisotropy=0..1`, `anisotropy_rotation=degrees` | Stretched highlights: brushed metal, hair, records |
| `iridescence=0..1`, `iridescence_ior=1.3`, `iridescence_thickness=400` | Colours of a thin film (thickness in nanometres): soap, oil, beetles, tempered steel |
| `transmission=0..1`, `ior=1.5` | Glass and liquids |
| `thickness=`, `attenuation_color=`, `attenuation_distance=` | How see-through matter colours the light that passes through that length; needs `transmission` |
| `specular=0..1` or a colour | Strength of the plain reflection of non-metals |
| `dispersion=` | Rainbows in glass; 0.2 is strong for glass, diamonds look right at about 0.8 |

- **Opacity:** `alpha_mode="opaque"|"mask"|"blend"`. The default is blend when the colour or an image has transparency, else opaque. `alpha_cutoff=0.5` is the mask's threshold; giving it alone selects mask.
- **Placement:** `uv' = uv_offset + rotate(uv_scale * uv)`, as Blender's Mapping node: `uv_scale=n` or `(u, v)`, `uv_offset=(u, v)`, `uv_rotate=` degrees counter-clockwise. One placement covers all images of the material. Images repeat.
- **UVs:** primitives have them. Give other parts UVs with `unwrap()`, `smart_project()` or `uv_project()`, before or after `mat`. `mat` warns when the faces it paints have none.
- **Files:** a path is read like `load()` reads a mesh. The server and WASM have no file access and use attached assets (at most 32); the npm commands attach the images a script names. Decoded images may take 512 MB in a scene, or 128 MB without file access.
- **Output:** `.glb`, `.usdz` and `.blend` embed the images, each once per file. Images reach the file unchanged unless they had to be packed: separate metallic and roughness images (with AO, if given) become one PNG, and so do colour and opacity. `.obj`, `.stl`, `.3mf` and `.step` carry no images.
- **Import:** `load("x.glb")` reads PNG and JPEG images stored in the file and the UVs they use. It leaves out images in other formats, images linked by URI, and an image on a different UV set from the material's first one, except an occlusion map on the second set. All images take the first one's placement, and samplers are read as repeating.
- **Preview:** the quick PNG preview shows colour, opacity, normal, AO and emissive images, and gives textured parts highlights and reflections from their metallic and roughness values. It does not show clearcoat and the light effects above; a [photograph](#photographs) does. Parts without images look as they always did.

## Painting

Paint is a stack of layers on a part. It is computed in 3D from the shape, so it needs no UVs and shows no seams, and it follows later moves, cuts and booleans. It becomes images when you [bake](#baking-and-game-ready-assets) it. Until then, previews and exports show plain colours and the log says so.

```text
can = box(1, 0.6, 1.4) | bevel(all, 0.04, 2)
  | smart_mat("painted_steel", color="#B5472A", wear=0.35, dirt=0.4, rust=0.2)
  | text_decal("FUEL-09", size=0.12, position=(0, 0.3), color="#eeeeee")
  | decal("hazard_stripes", position=(0, -0.5), size=(0.7, 0.12), wear=0.3)
  | bake(resolution=1024)
```

| Operation | What it does |
|---|---|
| `smart_mat("painted_steel", color=, color2=, age=, wear=, rust=, dirt=, scratches=, dust=, wet=, detail=1, variation=1, grain=, seed=0, scale=, faces=)` | A finished material, one of the [catalogue](materials.md). The strengths run from 0 to 1 and default to the material's own; `age` moves them all together. |
| `edge_wear(amount=0.4, width=, irregularity=0.7, reveal="steel", primer=true, depth=)` | Bare metal along outward edges, with chips and a primer line. `reveal` is a metal's name or a colour. |
| `dirt(amount=0.4, cavities=0.85, bottom=0.45, radius=, color=)` | Grime in recesses, inner corners and near the bottom. |
| `dust(amount=0.4, direction=(0,0,1), scale=, color=)` | A light film on faces that look up. |
| `rust(amount=0.35, scale=)` | Patches of rust. With `source=` (a tag, a part or points) it runs down from there instead: `length=`, `radius=`, `direction=(0,0,-1)`, `streaks=true`. |
| `scratches(density=20, length=, width=, depth=, reveal="steel")` | Fine scratches. |
| `wet(0.6, puddles=0.4)`, `snow(0.5)`, `frost(0.5)`, `moss(0.4)` | Weather. Snow and moss take `direction=(0,0,1)`. |
| `mud(0.5, height=0.3)` | Splashes from below, up to that share of the part's height. |
| `stains(0.4)`, `oil(0.4)`, `soot(0.5)` | Marks in patches, or with `source=` (as for `rust`) running down from there; soot rises. |
| `peel(0.3, reveal="steel")` | Paint flaking off in patches, down to `"steel"`, `"wood"` or a colour. |
| `sun_fade(0.5)`, `smudges(0.4)`, `cracks(0.5, scale=, width=, depth=)` | Bleaching on the sunny side, finger marks in the shine, fine cracks. |
| `paint(color, metallic=, roughness=, emissive=, height=, opacity=1, ...)` | One layer of your own, limited by `faces=`, `mask=`, `pattern=`, `stroke=` and `expr=` (a [formula](#animal-bodies) of the place); all given limits must hold. |
| `decal(name, face="front", position=, size=, rotation=0, wear=0, color=, color2=)` | A sign or an image file, projected onto the surface. |
| `text_decal(text, face="front", size=, font="stencil", color=)`, `serial(text)` | Lettering; `font` is `"stencil"`, `"plain"` or a font file. `serial` is small and sits at the lower right. |

- **Materials:** about 150, with pictures in the [catalogue](materials.md) and as text in `marmor spec --topic materials_list`.
- **Size of the features:** they grow with the part by default, so a crate and a ship both look right in a picture of their own. `scale="real"` keeps them at the size they have in life (bricks 21.5 cm long, threads of a millimetre), for parts that stand next to each other; it reads `units()`. A number is the diagonal the features are proportioned to.
- **Age:** `age=0` is new, 0.5 the material's usual state, 1 a ruin. `wear=`, `rust=` and the others still set one kind of damage by itself.
- **Relief and blotches:** `detail=` multiplies the relief (0 to 10), `variation=` the uneven colour and shine (0 to 3).
- **Blending:** `blend="multiply"` (stains, varnish), `"screen"`, `"overlay"` or `"add"` tint what lies below instead of covering it. `flatten=1` takes the relief below away, as thick paint fills a wood grain. `clearcoat=1, clearcoat_roughness=0.05` varnishes the painted area.
- **Masks:** `noise`, `cells`, `stones` (cells with gaps between), `pebbles`, `rings` (tree rings, agate), `bands` (strata), `veins`, `cracks`, `edges`, `cavities`, `crevices`, `ridges`, `occlusion`, `up`, `down`, `top`, `bottom`; `"not up"` inverts one, and a list combines them. `amount=0.5` says how much is covered, `scale=` how large the features are. `softness=` (0 to 1, default 0.15) sets how gradually `noise` fades: chipped paint needs a hard edge, colour changes on skin, shell and rock about 0.5.
- **Sculpted surfaces:** `edges` and `cavities` look at hard edges only. `crevices` finds the grooves and `ridges` the raised lines of a smooth, dense surface such as a sculpt; `width=` is the size of the relief they look for (default 1.1 % of the part's diagonal). The roundness of the part itself does not count.
- **Grain:** `stretch=(x, y, z)` draws the `noise` mask out along that direction, as many times as the vector is long (1 to 100). `stretch=(0, 0, 6)` gives streaks six times as long as wide. Use one layer per limb, limited with `faces=`, when the limbs point different ways.
- **Patterns:** `stripes`, `checker`, `grid`, `dots`, `bricks`, `hex`, `weave`, `planks`, `tread`, `herringbone`, `scales`, `shingles`, `twill`, `knit`, `waves`, `knurl`, `panels`, `circuit`, `rubble` (the joints of irregular stones), `cobbles` (their domes), `crackle` (winding cracks), `strands` (strewn chips) and `leaves`, with `scale=` (one repeat), `width=` (0 to 1) and `angle=`. `pick=0.3` keeps 30 % of the pattern's pieces at random, `pick="vary"` gives each its own strength: tiles in slightly different shades.
- **Mapping:** `mapping="box"` (the default for patterns), `"triplanar"` (the default for `image=`), `"cylindrical"` (patterns round a pipe or drum), `"world"` (does not move with the part) or `"uv"`. `"uv"` uses the UVs the part already has, for example from `sheet(..., uv=true)` or `uv_fit`; an `image=` fills the 0..1 square once unless you give `scale=`. A part without UVs is refused, because the bake makes its own later. With two sizes, `scale=(u, v)`, a pattern follows UVs that are stretched. `"along"` works them out: a braid, a knurl or a thread with `scale=0.002` has repeats of that size in model units, both round and along a `tube()` or `cyl()`, and it closes round the tube.
- **Strokes:** `stroke=[(x,y,z), ...]` paints along a path with `radius=` and `falloff=`; `stroke=[[...], [...]]` takes several paths in one layer. A fourth number per point scales the radius. The distance counts in space, so a thin line needs points on the surface: `snap=true` moves them there and fills in long stretches, for cracks, stripes and seams on rounded or subdivided parts. Without it a warning names the part and its layers when more than half of a layer's points lie beside or under the surface, so far from it that less than half of their paint shows: further than the radius times `1 - falloff/2`. Points deep under a stroke that does show do not count, nor does the end of a stroke that goes on past the part, as a stripe over several panels does.
- **Decals:** `position=(right, up)` counts from the middle of `face`. On a round part leave out `face` and give a point `(x, y, z)` on the surface. Built in: `hazard_stripes`, `warning`, `high_voltage`, `radiation`, `arrow`, `chevrons`, `circle`, `ring`, `cross`, `panel`, `frame`, `barcode`, `gauge`, `vent`.
- **Order:** later layers cover earlier ones. `weathered=true` puts a `paint` or decal under the weathering instead of on top.
- **Glass and other see-through parts** are painted like any other: dust on a visor, mud on a windscreen, a sticker on a pane, `smart_mat("glass", dirt=0.4, scratches=0.3)`. Paint hides what lies behind it as far as it covers it: `opacity=0.9` on glass with `alpha=0.3` leaves 7 % to see through. `blend="multiply"` and the other blends only tint, and the glass stays as clear as it was. The preview of an unbaked part shows none of it, as with all paint.
- **Joined pieces** take the target's material and paint. `add(b, material_mode="transfer")` keeps each piece's own.
- **Sizes** default to a share of the part's diagonal. `seed=` changes the random pattern and nothing else.
- Bevel hard edges before painting; a perfectly sharp edge has no face to show wear in the preview.

## Baking and game-ready assets

`bake()` turns paint, materials and shape into images: colour, normals, occlusion with roughness and metallic, and emission when used. As a statement it gives the whole scene one texture set and one material; as an operation it bakes one part.

```text
base = box(2, 2, 0.3) | bevel(all, 0.04, 2) | smart_mat("concrete")
post = cyl(0.3, 1.5) | on(base) | bevel(all, 0.03, 2) | smart_mat("worn_brass", wear=0.4)
bake(resolution=512)
```

| Argument | Meaning |
|---|---|
| `resolution=1024` | Pixels a side, 64 to 8192. At most 2048 on the server and in WASM. |
| `parts=["a", "b"]`, `atlas=true` | Which parts; `atlas=false` makes a texture set per part (statement only). |
| `uv="auto"` | A single part keeps its UVs when they fit inside the square without overlaps. Of several parts, those whose UVs come from a loaded file or an op that lays them out (`unwrap`, `uv_project`, `uv_rectify`, `uv_fit`, `pack_islands` and so on) keep them: just as they are when they share the square without overlaps, else each layout is packed as one block beside the new islands of the others. The log says `own UVs kept`, or why a part was unwrapped again. In `bake`, `"keep"` insists on them as they are; `game_ready` knows only `"auto"` and `"unwrap"`. `"unwrap"` always makes new ones. Where a layout stays as it is, an image of the same size is taken over texel by texel, and the shade in its occlusion image stays. |
| `samples=4`, `padding=` | Samples per texel (1, 4, 9 or 16; of the 4, two are enough where they look alike) and texels between islands: 1/256 of the side by default (8 at 2048, never less than 4), so that neighbours do not mix in the smaller images an engine uses from afar. A model of thousands of thin strips gets sharper paint with less. It is rounded up to steps of 4 at 2048 px and of 8 at 4096. |
| `ao_rays=24`, `ao_distance=` | Occlusion quality, and how far away a surface still shades. |
| `ao_pose="talk:0.45"` | The pose that shade is measured in: a clip at a time in seconds, or a shape key at full (`"jawOpen"`) or at a value (`"jawOpen:0.6"`). A mouth baked shut stays black when it opens, and so does the frame behind a closed door. The model itself stays as it is. On one part: shape keys only.<br>**A list, up to 8:** `ao_pose=["rest", "shade:0"]` measures each pose and keeps the lightest value of every texel, so shade stays only where it is dark in all of them. Use it for limbs: at rest a strap leaves a black patch that shows when the arm bends, and bent the calf blackens the hollow of the knee. `"rest"` is the model as it stands. Each pose costs its rays again (the paint is done once), and only one pose is in memory at a time. `ao_alone` holds in each pose. `dirt`, `dust` and the masks `cavities` and `occlusion` read this same shade and follow it, as they do with one pose; `crevices`, `edges` and `ridges` come from the shape at rest. The shade on a second UV set, under a trim sheet, is always measured at rest. |
| `ao_alone=["pad_*", "pouch_*"]` | Parts that move against the others: armour pads, pouches, a lid. The parts that fit one entry (`*` stands for any letters) shade each other, and nothing else; nothing shades them either. Without it a pad leaves a black patch on the sleeve when the arm comes down. Give left and right, or parts that move apart, an entry each. For a bake of the scene and `game_ready`. |
| `maps=[...]` | Further images: `height`, `ao`, `curvature`, `thickness`, `position`, `world_normal`, `id`. They come out as [texture files](#texture-files), not in the `.glb`. `height` is a displacement map with 16 bits: painted relief and, with `from=`, what the high part adds along the normal. Middle grey (0.5) is the surface; the log gives the distance from black to white, which is the renderer's scale (Blender's Displacement node: *Midlevel* 0.5, *Scale* that distance). |
| `focus=["screen"]`, `focus_scale=3` | Parts that get more texels than the rest, 1 to 16 times as many per unit of length: small screens, gauges and labels in a large scene. `*` stands for any text: `"gauge_*"`. |
| `from=`, `cage=` | Read a detailed model onto this one (operation only). `cage` is the search distance, measured from the two models by default. Parts of this model that hang closer over it than that (a cuff over a hand) are kept out. |

High to low: model the detail, then bake it onto something simple in the same place.

```text
high = box(2, 0.3, 1.4) | bevel(all, 0.05, 3) | cut(box(0.8, 0.1, 0.6), at=(0, -0.15, 0)) | smart_mat("painted_steel")
low = box(2, 0.3, 1.4) | bake(from=high, resolution=512)
del("high")
```

**Paint on glass:** see-through faces with paint get a texture set of their own, `atlas_glass`, for each kind of glass (transmission, `ior`, light effects), as fine as the texture of the other parts. Its base colour has the opacity in the alpha channel, and the `.glb` blends it (`alphaMode: "BLEND"`). `transmission` and `ior` stay on the material, and a `Transmission` image keeps light from passing through the paint. The log says `paint on 52 see-through face(s) -> 512x512 px with its opacity`. In `game_ready` each group has its own, and the part stays one separate mesh. See-through faces without paint keep their material, as ever. Paint is not shown on cut-out pictures (`alpha_mode="mask"`) and on see-through pictures that several faces share, such as leaves and hair cards, nor with `from=`; a warning names the parts.

`mesh_maps(show="curvature")` puts one map on the part so that you can look at it: `curvature`, `ao`, `thickness`, `position`, `normal`, `id` or `height`.

`game_ready(target_tris=8000, texture_size=2048, lods=[1.0, 0.5, 0.2], collision="convex", name="asset")` replaces the scene with `asset_LOD0`, `asset_LOD1`, ... and `asset_collision`, and reports triangles, draw calls, texture memory and how well the outline matches the original.

Bones are kept: when the parts carry an `armature`, every level gets the bones and the weights of the nearest point of the original, and all levels share one skeleton (`asset_armature`) in the `.glb`. Parts of one character must hold the same bones in the same places; a part without bones follows the first one, and the report names it.

**Groups** keep pieces of an asset apart, so that an engine can hide a helmet, swap gear or give the face its own material:

<!-- fragment: the parts of the character are made earlier -->
```text
game_ready(target_tris=30000, texture_size=2048, name="hero", engine="unity",
  groups=[("head", ["head_*", "eye_*"], 2048, 0.35), ("helmet", ["helmet_*"], 1024), ("gear", ["strap_*", "pouch_*"], 1024)])
```

- Cut-out cards in a named group become one mesh with levels, even if they are only a few (three feathers of a bundle).
- Each group is a mesh with levels of its own (`hero_head_LOD0`, `hero_head_LOD1`, ...), with its own texture set and only its own shape keys. Every part that fits no group goes into the main mesh `hero_LOD0`, ...; when all parts are in groups there is none.
- `*` stands for any letters. A part goes to the first group it fits, so write `("helmet", ["head_helmet*"])` before `("head", ["head_*"])`.
- After the names, a number of 16 or more is the side of the textures (otherwise `texture_size`), and one up to 1 the share of `target_tris`. Groups without a share, and the main mesh, divide the rest by size and detail.
- In the `.glb` all of them hang on one skeleton, `hero_armature`: one skin, one set of joints, so one animation moves everything. In USD they are meshes under one `SkelRoot`, and the variant set `LOD` switches all of them together.
- Occlusion: the main mesh shades itself and the groups. A group shades only itself, so no dark stain is left where a helmet or a pouch was taken off. For the same reason `remove_hidden=true` does not drop a face because a helmet covers it.
- Parts on a joint and see-through parts stay separate as always; a moving part in a group wears that group's textures.
- **Cards** (hair, brows, leaves: see-through parts of 8 or more loose sheets, at most 64 triangles each on average, 256 for sheets with a cut-out picture) are the exception. All see-through parts of one group that wear the same material as the cards become one mesh for each level, so twenty layers of hair are one draw call. Two parts of one kind, `head_hair_1` and `head_hair_2`, give `hero_head_hair_LOD0`; parts of several kinds take the name of the material. Sheets of one mesh may cross each other. A group may consist of cards alone: `("hair", ["head_hair_*"])` before `("head", ["head_*"])` gives `hero_hair_LOD0`, which a helmet can hide without hiding the brows.
- A lower level of cards leaves out whole cards until its share in `lods` is reached. Those that lie under or over others go first, so the many layers on the crown thin out before the single one over the ears; the cards beside a gap get wider, at most to three times their area. Each kind of part loses its own share, so small brows do not go before long locks. Pictures, bones, shape keys and normals stay as they were. Cards do not count for `target_tris`; the report gives their triangles for each level and the number of see-through draw calls.
- A part that brings its own UV layout (a UV op, or `load()` of a file with UVs) and is alone in its group keeps the layout as it is, and with a texture of the group's size every texel of it. The lower levels have the same layout and wear the same images. Give a tailored suit or a sculpted face a group of its own. Beside other parts the layout becomes one block of the common texture.

Triangles go where a part moves: every edge is judged in all shapes the part will take, not only at rest. These are its shape keys at full, some moments of its clips and, when it has bones, every joint bent by 45 degrees both ways. No face turns over in a key or a clip.

```text
body = cyl(0.5, 1.2, segs=48) | bevel(all, 0.04, 3) | smart_mat("painted_steel", color="#3F6B52")
cap = cyl(0.2, 0.2) | on(body) | smart_mat("rubber")
game_ready(target_tris=600, texture_size=512, lods=[1.0, 0.4], name="drum")
```

- Each LOD has its own, smaller textures. Previews and merged exports show LOD0 only; `.glb` with `--scene` holds every LOD and the collision shape as separate nodes.
- `collision` is `"convex"`, `"convex_parts"` (one hull per part), `"box"` or `"none"`. A part takes up to 60 triangles and the single hull 124; `collision_tris=300` sets a limit for the whole shape. Where that is too little for a hull per part, neighbours share one, those first whose common hull adds the least room.
- A part with many openings (a lattice, a bush of bare branches) cannot get below about 20 triangles for each of them. In the levels after the first, `game_ready` therefore closes the smallest openings and cuts the thinnest bars until the level comes close to its share; the part stays closed and in one piece. A part of many closed pieces (a mushroom carpet, a clump of reeds) gets stems with fewer sides instead, grown back to their volume; from 16 pieces on, where even that is too much, the smallest pieces are left out of that level.
- `engine=` names the collision shapes as that engine reads them on import, and leaves the lower levels to engines that make their own. What you write out in `lods=` and `collision=` comes first. `"unity"` also leaves out sheen: glTFast does not show it, but would load its images.

  | `engine=` | Collision shapes | Usual `lods` |
  | --- | --- | --- |
  | none, `"unity"`, `"three"` | `asset_collision`, one mesh | `[1.0, 0.5, 0.2]` |
  | `"unreal"` | `UCX_asset_LOD0_01`, `_02`, ...: one mesh per hull | `[1.0]` |
  | `"godot"` | `asset_convcolonly`, or `asset_1_convcolonly`, ... for several | `[1.0]` |
  | `"roblox"` | none: Roblox makes its own | `[1.0]` |
- `target_tris` and each share in `lods` count the whole asset, moving parts included. For a model already under `target_tris`, the lower levels are shares of its own triangle count.
- Parts on a `joint` stay separate so they can move, with their origin on the pivot. The collision shape leaves them out: a wheel or a door needs a collider of its own.
- Moving parts have LODs too. In the script a moving part `wheel` keeps its name as the full level, and `wheel_LOD1`, `wheel_LOD2`, ... hang on it. In the `.glb` the node `wheel` has the pivot and the joint but no mesh, and holds `wheel_LOD0`, `wheel_LOD1`, ...: move `wheel`, and show one of the levels under it.
- To switch level, show every node whose name ends in the same `_LODn`, on the body and the moving parts alike. All parts of one level share one texture set.
- In the `.glb` one node named after the asset holds the LODs, the collision shape, the glass and the moving parts. A joint to a merged part hangs on that node.
- `cage=` is how far the bake looks for the original surface. Set it small (`0.004` for a car in metres) when surfaces lie close behind each other. Lower LODs look further by themselves.
- Glass and other see-through parts keep their mesh and material (paint on them becomes a picture, see above), and cast no occlusion on what is behind or inside them.
- **Ambient occlusion map:** when parts wear [shared sheets](#tiles-trim-sheets-and-texel-density), the corners and contacts of the whole model are baked into one small image on a second UV set, where every face has its own place. The `.glb` reads it through `occlusionTexture.texCoord = 1`; an engine can use the same UVs for baked light. A sheet's own fine occlusion moves into its colour. Baked props keep the occlusion of their atlas, and a moving part shades only itself.
  - `ao_map=false` leaves it out. `ao_map_size=` sets its side (64 to 4096, at most 2048 on the server and in WASM); by default it aims at 32 px per metre and takes up to 2048 px. Lower LODs get smaller ones.
  - `ao_strength=1` (0 to 1) says how much of it shows, `ao_distance=` how far away a surface still shades: a fifth of the model by default, and at most 2.5 m.
- `attr("detail", expr=)` on a part says how many times smaller than elsewhere its triangles stay at a place (0.25 to 8): `attr("detail", expr="2.5 if y < -4 else 1")` for the beak of an animal that is one body. The number of triangles stays the same, the rest of the part pays.
- `focus=` and `focus_scale=` work as in `bake()`. `focus_tris=3` gives the same parts about three times more triangles
  (1 to 16) on every level: eyes stay round on a big animal, whose skin would take nearly all of the budget.
- `near_only=["thorns"]` shows small parts on LOD0 alone; `near_levels=2` keeps them on the first two levels. Hundreds of
  thorns, screws or berries cannot be made much simpler than a few triangles each, and from far away nobody sees them.
  The other parts take over their triangles. `*` stands for any letters. A group or a moving part may be named too.
- `remove_hidden=true` drops whole parts that cannot be seen from outside. `keep_source=true` keeps the original parts.
- `join_fixed=true` makes every part on a `fixed` joint one mesh with the moving part that carries it, on every level: a door with its bolts, handle and glass frame is one draw call. Without it each of them stays a node of its own; the log counts them. Parts that are bolted to something that stands still go into the asset's main mesh. What hung on a joined part (a lever on a handle), and its sockets, go on with the carrier. Not together with `keep_source=true`; parts with bones stay separate.
- `stand_in=[("slab", "slab_plain")]` makes the levels of `slab` from `slab_plain`, the same shape without cracks, grooves or pores, and bakes the detailed part onto them. Few triangles then hold the outline instead of following every crack as dark spikes. Both parts lie in the same place and are about as large; the calm one lends its shape only and is taken out of the scene. Not for parts with bones or shape keys.
- Copies made with `inst` are refused; use `array(..., union=false)` or separate parts.

The same script gives the same pixels every time. Bake last: edits to the shape after a bake keep the old images.

### Texture files

Export to a folder whose name ends in `.textures` to get the images as files. The word before it says how to pack them: `out/unity.textures`, or `out/crate.unity.textures`. This works for `--out` and in the native MCP server's `out` and `paths`, not in the npm package.

| Folder | Files per material |
|---|---|
| `unity.textures` | BaseColor, Normal, MetallicSmoothness, Occlusion |
| `unity_hdrp.textures` | BaseColor, Normal, MaskMap |
| `unreal.textures` | BaseColor, Normal (green down), ORM |
| `godot.textures`, `three.textures`, `gltf.textures` | BaseColor, Normal, ORM |
| `separate.textures` | BaseColor, Normal, AO, Roughness, Metallic |

Emissive and the maps from `maps=` are added when there are any. An occlusion map on the second UV set is always a file of its own, `<name>_AO_UV2.png`: it does not fit into an image that is read with the first set.

## Tiles, trim sheets and texel density

A baked texture is spread over the whole model, so a building gets few pixels per metre and looks blurred close up. Shared textures that repeat keep it sharp. A texture looks sharp from `935 / (pixels per metre)` metres away, on a screen of 1080 lines with a 60 degree view from top to bottom: 512 px per metre from 1.8 m, 256 from 3.7 m.

```text
_w = box(1.3, 0.2, 1.3) | smart_mat("concrete", scale=2)
_r = box(1.3, 0.05, 0.12) | bevel(sharp, 0.01, 2) | smart_mat("painted_steel", color="#B8862B")
tile_sheet("concrete", "_w", size=1, resolution=512)
trim_sheet("metal", ["_r"], size=1, resolution=512)
wall = box(6, 0.3, 3, z0=0) | uv_tile("concrete")
rail = box(6, 0.1, 0.12, z0=1, at=(0, -0.2, 0)) | uv_trim("metal", "r")
texel_density()
```

| Statement | Meaning |
|---|---|
| `tile_sheet("name", "_part", size=, resolution=)` | Photographs the middle `size` x `size` of a painted part as a texture that repeats both ways. An upright part is seen from the front, a flat one from above. Paint is fitted to repeat; modelled joints have to repeat after `size` themselves. |
| `trim_sheet("name", ["_a", "_b"], size=, resolution=)` | Each part, modelled along x at real size, becomes a horizontal strip that repeats along its length. The first is at the top. `cutout=true` turns the gaps into holes; a part shorter than `size` then holds single pieces (feathers, leaves), with x = 0 at the left edge of the picture. |
| `tile_sheet("name", color_map="brick.png", normal_map=, orm_map=, ..., size=2)` | The same from your own pictures. `size` is the real width the picture shows. |
| `trim_sheet("name", color_map="metal.png", strips=[("rail", 0, 128), ("panel", 140, 600)], size=2)` | Your own trim sheet; each strip is its name and its first and last pixel row, counted from the top. |
| `tree \| billboard(sides=3, resolution=1024, name="tree_far")` | Upright see-through pictures of a plant, crossed on its middle axis, side by side on one square texture: two triangles each. The last level of a tree, a bush or a tuft of grass. The pictures hold the shade already. Not for thick trunks and other solid shapes, there the crossing shows. |
| `texel_density()`, `texel_density(["a", "b"])` | Reports the pixels per metre of the scene or of some parts, and names the lowest. |

| Operation | Meaning |
|---|---|
| `uv_tile("concrete", faces=, scale=1, turn=0, offset=(0,0), up=, wrap="auto", tint=)` | Lays the texture on at real size, by position in the model, so that neighbours continue each other. Round bodies are unrolled with the seam at the back. `uv_tile(size=2)` does it for a picture the part already has. |
| `uv_trim("metal", "rail", faces=, along="long", flip=false, real=false, offset=0, up=, wrap=, tint=)` | The strip fills the width of each surface and runs along it. `real=true` keeps its real size, `along` is `"long"`, `"level"`, `"up"`, or `"grid"` for a ribbon that bends (a seam on cloth, the tape of a zip, a weld): the strip follows its quads, along the longer side of the grid. |
| `uv_fit("front", px=(x,y,w,h), fit="stretch", turn=0, flip=false, group="each", image=, up=, wrap=)` | A rectangle of a picture on each selected surface: labels, screens, signs. `px` counts pixels from the picture's top left, `region=((u0,v0),(u1,v1))` is the same in UV units, neither means the whole picture. `fit` is `"stretch"`, `"cover"` or `"contain"`. |
| `texel_density(512, faces=, texture=2048)` | Scales each UV island about its own middle to that density. |

- `bake()` and `game_ready()` leave surfaces on a sheet as they are, on every level of detail, and bake only the rest. `mat(..., shared=true)` asks the same for any picture material.
- Paint or a decal on a part that wears a sheet sends that part back into the bake. The log names such parts.
- `tint="#ccbbaa"` multiplies the sheet's colour. Each tint is one more material.
- On a tilted cylinder or beam the picture follows the part; `up=(x,y,z)` names another direction.

### Wireframe, density and first-person pictures

Add `+wire`, `+tris`, `+clay`, `+rig` or `+density` to any `view`, in the command line's `--view` and in MCP's `view`:

| View | Shows |
|---|---|
| `iso+wire` | The finished picture with the mesh's own edges over it |
| `iso+tris` | The same with the triangles an engine draws |
| `iso+clay` | The mesh over plain grey, without textures |
| `iso+rig` | Bones (blue), joint axes with their travel (orange) and [sockets](#sockets) (magenta, the arrow is the front), with names; paler where they are behind the surface |
| `iso+density`, `iso+density=512` | Pixels per metre as colours: green on target, orange half, red a quarter or less, blue double, violet four times |
| `iso+photo` | A path-traced photograph, see below |
| `iso@open:0.8`, `iso@open` | A [clip](#animation-clips) at 0.8 s, or four moments of it |
| `iso` or `iso@open` into a `.gif` | A [film](#films): the model turning once, or the clip playing |

A camera at eye height shows what a player sees: `--eye X,Y,Z --look X,Y,Z --fov 60 --size 1280x720 --mode shaded`, in MCP `camera: {eye: [x,y,z], look: [x,y,z], fov: 60, size: [1280,720], mode: "shaded"}`. `mode` is `shaded`, `wire`, `tris`, `clay`, `density` or `blur`; overlays may also stand in the view (`--view iso+wire`); several cameras, each `--eye … --look …` with its own `--fov`, give one sheet of pictures (what is not said again stays); `blur` colours each pixel by how far its texture is enlarged there, green for sharp and red for blurred, and reports the shares.

### Photographs

`iso+photo` follows the light itself: reflections of one part in another, glass that bends and tints, soft shadows, light bounced between walls, lamps that light the room. It needs no graphics card and takes seconds instead of milliseconds. The same script gives the same picture on every computer.

```bash
marmor render lamp.marmor --scene --out lamp.png --view iso+photo --size 1024
marmor render car.marmor --scene --out car.png --view iso+photo=256+light=sunset+exposure=0.3 --size 1600
marmor render room.marmor --scene --out room.png --eye 2,-3,1.6 --look 0,0,1 --fov 50 --size 1280x720 --mode photo --fstop 2.8
marmor render stag.glb --out stag.png --eye 3,-4,1.5 --look 0,0,1 --fov 30 --size 1920x1080 --mode photo=40+light=studio+tris   # the photo with its triangles drawn over it
```

| Part of the view | Meaning |
|---|---|
| `+photo`, `+photo=256` | Samples per pixel, 48 by default, at most 4096. A noise filter cleans the rest. Twice as fine takes four times as many. |
| `+light=studio` | Two soft boxes on a light backdrop (default). `soft`: even product light. `dark`: a black studio with rim lights, for glowing and shiny things. `sun`, `sunset`, `overcast`: outdoors. |
| `+exposure=0.5` | Stops brighter or darker, on top of the automatic exposure. |
| `+clay`, `+wire`, `+tris` | Join them: `iso+photo+clay+wire` shows the topology over a clay picture. |
| `fstop` (`--fstop`) | With an eye camera only: a lens opening. 2.8 blurs what is nearer or farther than the point looked at, 16 hardly anything. |

- Emissive materials light the scene. A lamp needs `emissive_strength` of about 5 to 50 to do so.
- Inside a closed room the lamps in the script give the light, and the exposure adapts to them.
- Glass needs a real thickness: a solid pane or a vessel with walls (`shell`), not a single sheet.
- Edges want a bevel. A perfectly sharp edge catches no light, in life and here.
- Texture resolution shows. Bake at 2048 for a picture of 1000 pixels and up.
- Tone mapping is Khronos PBR Neutral, so a colour you ask for is the colour you see in soft light.

## Animation clips

`animate("clip", "target", ...)` moves a part on its [joint](#export-and-import-formats), a bone of an `armature` or a [shape key](#attributes) over time. The `.glb` and USD files hold the clips; the model itself stays in its rest pose.

```text
frame = box(1.2, 0.2, 2.2)
door = box(0.9, 0.05, 2, at=(0, -0.13, 0)) | joint("frame", "revolute", axis="z", limits=(-110, 0), pivot=(0.45, -0.13, 0))
bolt = box(0.1, 0.03, 0.04, at=(-0.35, -0.17, 0)) | joint("door", "prismatic", axis="x", limits=(0, 0.08), pivot="center")
fan = box(0.5, 0.02, 0.08, at=(0, 0.12, 0.6)) | joint("frame", "revolute", axis="y", pivot="center")
animate("open", "bolt", [(0, 0), (0.3, 0.08)])
animate("open", "door", [(0.3, 0), (1.5, -100)])
animate("spin", "fan", [(0, 0), (1, 360)], ease="linear", loop=true)
```

One line per moving thing. Lines with the same clip name play together; a second line for the same thing replaces the first.

| Argument | Meaning |
|---|---|
| `[(seconds, value), ...]` | A part on its joint: degrees about the axis (`revolute`), or a distance along it in model units (`prismatic`). A key outside the joint's `limits` is an error. |
| `turn=[(s, (rx, ry, rz)), ...]` | A bone: degrees about x, then y, then z of the model, about the bone's head and on top of its parent, as `pose` writes them. |
| `move=[(s, (x, y, z)), ...]` | A bone: distance from its rest place. |
| `scale=[(s, 1.2), ...]` | A bone: size, one number or `(sx, sy, sz)`. |
| `shape=[(s, 0.5), ...]` | A shape key, with its name as the target: its value, within the key's own range (0 to 1 by default). |
| `ease="smooth"` | `"smooth"` speeds up and slows down, and rests where the movement turns back; it never passes the value of a key. `"linear"` keeps a constant speed, `"step"` jumps. |
| `loop=true` | For the whole clip. A loop must end on its start value; for a turn without limits, full turns count as the same value. |
| `length=1.2` | For the whole clip, in seconds; the last key by default. A loop returns by itself in the time after the last key. |
| `part="body"` | Only the skeleton or the shape keys of this part, when several have a bone or key of that name. Without it, every part with that key moves along. |

```text
def rig(p) = p | armature(bones=[("hip", (0,0,0), (0,0,1)), ("chest", (0,0,1), (0,0,2), "hip")])
body = cyl(0.3, 2, at=(0,0,1)) | subdivide(3) | rig()
animate("nod", "chest", turn=[(0, (0,0,0)), (0.4, (0,35,0))], length=1, loop=true)
animate("nod", "hip", move=[(0, (0,0,0)), (0.4, (0.1,0,0))])
```

```text
lid = sphere(1) | shape_key("blink", offset="(0, 0, -0.4*max(0, z))")
animate("blink", "blink", shape=[(0, 0), (0.08, 1), (0.25, 0)])
```

- **Look at it:** `@` after a view shows a clip. `iso@open:0.8` is the pose at 0.8 s, `front@open` four moments of the clip in one picture (left to right, top to bottom; a loop leaves out its last pose, which equals the first). The frame stays the same for the whole clip. It works with overlays (`iso+wire@open:0.8`), in `--view` and in MCP's `view`.
- **Watch it:** the same view into a `.gif` file plays the clip, see [films](#films).
- **Through a camera:** `--view iso@open:0.8` together with `--eye` and `--look`, or with `--scale`, shows that moment from there; into a `.gif` file it films the whole clip, in any picture format (`--size 1280x720`). In MCP and JavaScript the camera takes `pose: "open:0.8"`; `film: true` in JavaScript gives the bytes of the `.gif`.
- `game_ready()` keeps the clips: moving parts, bones and shape keys keep their names, and all levels of detail follow. Clips can also be written after it.
- `del("open")` removes a clip.
- `.glb`: one animation per clip. Smooth movement is written as up to 24 straight steps between two keys (more in a long turn), because programs differ in how they read curves. `extras.marmor_loop` says whether it loops; glTF has no such setting, so set it in the engine too.
- USD: a variant set `Clip` on the root prim, with the first clip chosen, at 24 time codes per second. `customLayerData` lists each clip's length and loop.
- `.blend` has them as actions. `.obj`, `.stl`, `.3mf` and `.step` hold no movement.
- Without `--scene` a file holds one part: its bones and shape keys are animated, joints are not.

### Films

A `.gif` file is a picture that moves. With a clip it plays the clip, without one the model turns once on the spot:

```bash
marmor render robot.marmor --scene --out walk.gif --view right@walk --size 480
marmor render robot.marmor --scene --out turn.gif --view iso --size 480
marmor render robot.marmor --scene --out hero.gif --view iso+photo=32+light=soft --size 480
```

- 25 pictures per second. One turn takes 5 seconds (72 pictures, 5 degrees each); `iso@turntable:1.26` is one picture of it, a quarter turn in. A clip's own length counts, up to 30 seconds. All pictures share one camera, so nothing jumps.
- A looping clip starts again without a break: the last picture, which equals the first, is left out. Any other clip stays on its last pose for a second.
- Every overlay works (`iso+wire`, `iso+clay`), and `+photo`, one photograph per picture: start with `+photo=8` and a small `--size`.
- 255 colours for the whole film, mixed from a fine pattern where a gradient needs more. Only what changed from one picture to the next is stored: a clip at 480 px takes a few hundred kB, a turn 1 to 3 MB.
- In MCP: `eval` or `export` with `out: ["walk.gif"]` and `view: "right@walk"`. In JavaScript: `exportMesh(code, "gif", { view: "right@walk" })`.
- For a film of better quality, render single pictures (`iso+photo@walk:0.04`, `:0.08`, ...) and join them with a video program.

## Sockets

A socket is a named point with a direction: where the hand closes, the flash appears, a sight is mounted, a light shines. Files hold it as an empty node, so it costs nothing to draw.

```text
frame = box(0.03, 0.2, 0.03)
slide = box(0.03, 0.2, 0.02, at=(0, 0, 0.026)) | joint("frame", "prismatic", axis="y", limits=(0, 0.03), pivot="center")
socket("muzzle", at=(0, -0.1, 0.026), part="frame")
socket("eject", at=(0.015, 0, 0.03), facing="right", part="slide")
socket("rail", at=(0, 0.06, 0.036), part="slide")
sight = box(0.012, 0.02, 0.01, at=(0, 0, 0.005)) | attach("rail")
```

| Argument | Meaning |
|---|---|
| `at=(x, y, z)` | Where, in the model as it stands. With `bone=` the bone's head by default. |
| `facing="front"` | Which way it points: `front` (-Y, the default), `back`, `left`, `right`, `up`, `down` or `(x, y, z)`. Its up stays as near to +Z as it can. `rot=(rx, ry, rz)` turns it freely instead. |
| `part="slide"` | It moves with this part. Without it, and with several parts, it belongs to the model as a whole. |
| `bone="hand_R"` | It moves with this bone. `part=` picks the skeleton when several have such a bone. |

- **`| attach("rail")`** puts a part on a socket: model it around the origin, facing front; it lands turned and in place, and becomes a `fixed` child of the socket's part. `hang=false` only places it. Write the socket first: moving it afterwards does not move the part.
- **Look at it:** `iso+rig` draws all sockets, joints and bones; `right+rig@open:0.4` does so in the pose of a clip.
- `game_ready()` keeps them, on moving parts and bones too. With `engine="unreal"` each gets the prefix `SOCKET_`.
- **`.glb`:** a node with that name, the front along its local +Z, up along +Y, as glTF models face, and `extras.marmor_socket`. Blender shows an Empty.
- **USD:** an empty `Xform` with `userProperties:marmor_socket`. One on a bone stays at its rest place in a clip, because a `Skeleton` cannot hold children that move with it.
- `.obj`, `.stl`, `.3mf` and `.step` have no place for them. Without `--scene` a file holds the sockets of its own part.
- `del("rail")` removes a socket; the same name written again replaces it.

## Normals tools

Normals tools change shading only; no vertex moves. `add`, `cut` and `intersect` of pieces shaded differently (`flat()`, `smooth(20)`, the default 30) keep the look of each: the result takes the widest angle, and edges that only the crisper piece shows as creases are marked sharp. Custom normals are stored per face corner in each face's own frame, so they follow moves, rotations and uniform scales. The edit tools below (all but `weighted_normal` and `normal_edit`, which are modifiers) store a normal as Blender stores it: as two 16-bit angle factors in its smooth fan's corner normal space, shared by the fan, so a normal comes back quantised, and snapped onto the fan's reference edge when it lies within 0.81 degrees of it, exactly as in Blender. They are written to `.glb` (`NORMAL`) and `.obj` (`vn`, with `vt` when every face has UVs) and used by the preview renderer; `.obj` import turns `vn` given on every face corner into custom normals. Every smooth-shaded part (`smooth()`, sharp marks or custom normals) writes `vn` per corner and `s 1` / `s off` per face, so Blender's OBJ import shades it as the `.glb` does; a flat part writes neither. `.obj` import reads `s` groups back: faces in `s off` stay flat, and edges between different groups (or next to a flat face) become sharp marks. Sharp marks follow the same shading rule as unmarked parts (each corner averages the faces at its vertex within the smoothing angle of its own face); a vertex no sharp edge touches shades exactly as without marks. `flat()` drops them; after an operation that changes the topology they are dropped with a note (sharp marks are kept by position, like seams).

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `mark_sharp("edge sel")`, `mark_sharp(verts=)`, `mark_sharp(angle=30, edges=, extend=false)` | Mark Sharp, Set Sharpness by Angle | Marks edges sharp (or every edge whose faces meet at more than `angle`, among `edges=` when given; `verts=` marks every edge touching those vertices, Blender's Use Vertices). Edges within 0.001 degrees of `angle` count as not sharper (a 12-sided prism at 30 keeps smooth sides). Without `extend` (Blender's default) the flatter ones among them lose their mark; `extend=true` keeps existing marks. With `smooth()`, shading never blends across a sharp edge. |
| `clear_sharp("sel")`, `clear_sharp()` | Clear Sharp | Clears the selected marks, or all. |
| `point_normals(to=(0,0,0), verts="sel", invert=false, align=false, strength=1)` | Point Normals to Target | Each selected vertex's normal points at `to` (default the origin, Blender's Target Location; `align`: all parallel, from the selection centre; `invert`: away; `strength` < 1 is Blender's Spherize strength, blending with the current normal). Matches Blender's operator. |
| `average_normals(mode="custom_normal", weight=50, threshold=0.01, verts=)` | Average Normals | One normal per smooth fan of each selected vertex (corners joined across edges that are neither marked sharp nor sharper than the part's smoothing angle; on a flat part every face is its own fan), as Blender: corners are taken by increasing `1 / value` (value: face area, corner angle or both; face area for `custom_normal`), the level goes up whenever that key moves more than `threshold` from the level's first key, and each corner adds its face normal (`custom_normal`: its current normal) times `value / factor^level`, with `weight` mapped to the factor as in Weighted Normal. A box auto smoothed at 30 degrees keeps its face normals (every corner is its own fan); after `smooth()` its corners average. Within 0.05 degrees of Blender 5.1 on a displaced bevelled box in every mode. |
| `merge_normals("vertex sel")`, `split_normals("vertex sel")` | Merge / Split Normals | Corners of each vertex share their mean normal / take their face normal. |
| `set_normals_from_faces("face sel", keep_sharp=false)` | Set Normals from Faces | Vertices of the selected faces take the corner-angle weighted mean normal of the selected faces around them, as Blender (within 0.003 degrees). With `keep_sharp`, only the corners at the ends of smooth edges of the selected faces change, each with its whole smooth fan (Blender's rule). |
| `normals_tools("copy"\|"paste"\|"add"\|"multiply"\|"reset", vector=(x,y,z), absolute=false, verts=, faces=)` | Normals Tools | Blender's Normals Tools with `vector` as its normal clipboard (Blender's default mode is `copy`). `copy` (one face with `faces=`, or one vertex whose corner normals agree) changes nothing and reports the normal to paste. `paste` sets the selected corners to `vector` (`absolute`: each points from its vertex towards `vector`; a zero vector is ignored), `add` adds it and renormalises, `multiply` multiplies per component and renormalises, `reset` returns to the automatic normals. A result shorter than 1e-4 keeps the automatic normal, as in Blender. |
| `smooth_normals(factor=0.5, verts=)` | Smooth Normals Vectors | Each selected corner moves towards the normalised sum of every corner normal of the faces around its vertex: `(1 - factor) * own + factor * sum`, renormalised (Blender's formula). |
| `rotate_normals(angle, axis="z"\|"x"\|"y"\|(x,y,z), verts=)` | Rotate Normals | Turns the selected corner normals by `angle` degrees about `axis` (counter-clockwise looking down the axis), as Blender's Rotate Normals with a typed value. |
| `flip_normals(only_clnors=true, verts=)` | Flip (Custom Normals Only) | Reverses the selected corner normals without turning the faces; a part without custom normals is left as it is (Blender too). Blender's default (`only_clnors` off) turns the faces, which would put a solid inside out, so it is refused (`flip_faces` turns the faces of an open surface). |
| `clear_custom_normals()` | Clear Custom Split Normals Data | Back to the computed normals. |
| `face_strength("face sel", "weak"\|"medium"\|"strong")` | Face Strength | Default every face and `"medium"`, as Blender's Face Strength. Stored per face; read by `weighted_normal(face_influence=true)`. |
| `weighted_normal(mode="face_area", weight=50, threshold=0.01, keep_sharp=false, face_influence=false)` | Weighted Normal modifier | Per vertex (or per smooth fan with `keep_sharp`, split at sharp marks and the smooth angle), face normals weighted by area, corner angle or both; faces are taken from the largest value down and each step down by more than `threshold` divides the weight by Blender's factor: `weight / 50` up to 52, `(weight / 50 - 1) * 25` above (100 keeps only the largest value, 1 only the smallest). `face_influence` keeps only the strongest faces of each vertex (unset faces are medium). Matches Blender's modifier. |
| `normal_edit("radial"\|"directional", target=, center=<part origin>, offset=, parallel=false, size=, mix_mode="copy", mix_factor=1, mix_limit=180, vgroup=, invert_vgroup=false, faces=)` | Normal Edit modifier | Blender's formulas, with `center` as the object origin (default the part origin, see Part origin above). Radial: normals of an ellipsoid with the bounding box's proportions around `center + offset`, or around `target` with proportions `size` (the target object's scale, default 1,1,1). Directional (needs `target`): Blender measures each vertex from the target and points from there to the target, so the normal is `normalize(2*target - center - v)`; `parallel`: every normal along `target - center - offset`. Mixed with the current normals by `mix_mode` (add, subtract = new - old, multiply, copy), then turned from the current normal by `mix_factor` x the vertex group weight (`1 - weight` with `invert_vgroup`), at most `mix_limit` degrees. Unlike Blender, faces whose new normals point inward are not flipped. |

```text
panel = box(2, 1, 0.1) | bevel("all", 0.02, segs=3) | smooth(180) | weighted_normal(keep_sharp=true)
foliage = icosphere(1, subdivs=2) | normal_edit("radial")
can = cyl(1, 2, 48) | smooth(180) | mark_sharp("top_rim or bottom_rim")
```

## Procedural: points, sampling, volumes

Counterparts of Blender's Geometry Nodes point, instance and sampling nodes (`marmor spec --topic procedural`). Every seeded result is deterministic and bit-identical on every platform (integer random state).

### Points and instances

| Function | Blender node | What it returns |
| --- | --- | --- |
| `scatter(part, n \| density=10, seed=0, mode="random"\|"poisson", min_dist=0, sel=, density_expr=, normal="face"\|"smooth", get=)` | Distribute Points on Faces | `n` points (or `density` per unit area, Blender's default 10) uniform by area on the part, or on the faces of `sel`. `poisson` keeps every pair at least `min_dist` apart (dart throwing; Blender's default 0 keeps every point, as `random`; with `n` and no `min_dist` the distance follows from `n`); with `density=` and `min_dist=` the packing may hold fewer points. `density_expr="..."` is a per-point factor 0..1 (Density Factor) with `x y z nx ny nz index`. Count: with `density=` Marmor places exactly `round(density * area)` points (times the mean density factor); Blender's Random mode draws a Poisson-distributed count per triangle, so its total varies with the seed around the same mean. |
| `scatter_volume(part, n \| density=1, seed=0)`, `scatter_volume(part, mode="grid", spacing=0.3)` | Distribute Points in Volume | Uniform random points inside a closed solid (Blender's default density 1), or the nodes of a grid with spacing `h` (default 0.3): `floor(extent / h) + 1` nodes per axis, centred in the bounding box, kept when inside the part or on its surface. A 2 x 2 x 2 cube gives Blender's Grid counts: 125 / 343 / 27 points for `h` = 0.5 / 0.3 / 0.7. Blender anchors its lattice at the object origin instead of the bounding-box centre, so the two agree for parts centred on their origin. |
| `points_of(part, "verts"\|"edges"\|"faces", sel=)` | Mesh to Points | Vertex positions (area-weighted vertex normals), edge midpoints (mean normal of the edge's faces), face centroids (face normals), in index order. |

`get=` chooses what the three return: `"points"` (default, `[(x,y,z), ...]`, usable anywhere a point list is), `"normals"`, `"rotations"` (Euler XYZ degrees that turn +Z onto each normal, for `inst(rot=)`) or `"oriented"` (`[((x,y,z), (nx,ny,nz)), ...]`).

`inst(proto, at=..., align=, rot_random=, scale_random=, seed=)` is Instance on Points with Rotate / Scale Instances: with oriented points (or `align="normal"`) the prototype's +Z follows each normal; `align=part` takes the normal of that part's nearest surface; `align=(x,y,z)` one direction for all. `rot_random=deg` spins each instance about its local z by up to +-deg (`(rx,ry,rz)`: about each local axis); `scale_random=s` multiplies the scale by a factor in `1 +- s` (`(lo, hi)`: in that range). The order is the instance's own `rot=` / `scale=`, then the random part, then the alignment, then the position.

```text
ball  = sphere(1, segs=32)
spike = cone(0.05, 0, 0.25)
inst(spike, at=scatter(ball, 300, mode="poisson", seed=4, get="oriented"), rot_random=180, scale_random=0.3)
lawn  = box(6, 6, 0.1)
inst(cone(0.03, 0, 0.3), at=scatter(lawn, density=20, sel="top", density_expr="clamp(0.5 + noise(x, y, 0, scale=0.7), 0, 1)"))
cells = scatter_volume(box(2, 2, 2), spacing=0.5)
```

### Sampling and measures

| Function | Blender node | Result |
| --- | --- | --- |
| `raycast(part, origin, dir, get=)` | Raycast | `(hit, point, normal, dist)`; a miss gives `(false, origin, (0,0,0), -1)`. |
| `proximity(part, p, get=)` | Geometry Proximity | `(point, normal, dist)`: the closest surface point, its face normal and the distance; `get="inside"` tests whether `p` is inside a solid. |
| `sample_surface(part, p, get=)` | Sample Nearest Surface | `(point, normal, face)` with the smooth (interpolated vertex) normal and the face index. |
| `dist_to(part[, p], signed=false)` | Geometry Proximity distance | Distance from `p` to the surface (negative inside with `signed=true`). Inside a per-vertex expression (`displace(expr=)`, `set_position`, `density_expr`) it measures from the vertex. |
| `bbox(part, get=)`, `volume(part)`, `area(part)`, `centroid(part)` | Bounding Box, Mesh Info | `((min), (max))` or one of `"min"`, `"max"`, `"size"`, `"center"`; enclosed volume; surface area; centre of the volume (of the area for an open surface). |

`get="point"`, `"normal"`, `"dist"`, `"hit"` or `"face"` returns one item; `pick(list, i)` reads items of a result. A part named directly as the first argument is passed by reference and its search tree is cached, so `dist_to(other)` in an expression over thousands of vertices stays fast. Maths helpers: `exp`, `log`, `pow`, `hypot(a, b[, c])` (length of a vector), `min`, `max` (numbers or one list), `clamp(x, lo, hi)`, `floor`, `ceil`, `round` (half away from zero), `sign` (-1, 0 or 1), `len`, `sum`. `smoothstep(from, to, v)` gives a soft step from 0 to 1, with `from` > `to` it falls; paint formulas use the same order.

```text
ground = box(10, 10, 0.2, at=(0, 0, -0.1))
blob   = sphere(1, at=(0, 0, 1.3)) | displace(1, expr="0.2*exp(-dist_to(ground)*4)")
top    = raycast(ground, (1, 2, 10), (0, 0, -1), get="point")
```

### Volumes and signed distance fields

`sdf(part)` turns a closed part into a signed distance field value (negative inside); nothing is sampled until `to_mesh`. Every `sdf_*` function also takes parts directly and works as a pipe step on an sdf value.

| Function | Blender node | What it does |
| --- | --- | --- |
| `sdf(part)` | Mesh to SDF Grid / Mesh to Volume | The exact signed distance of a closed part. |
| `sdf_points(points, radius)` | Points to SDF Grid | The union of balls of `radius` around a point list (`[(x,y,z), ...]`, `scatter(...)`, `points_of(...)`) or a part's vertices, as an exact distance field that combines with the other `sdf_*` operations. |
| `sdf_union(a, b, blend=0)`, `sdf_cut(a, b, blend=)`, `sdf_intersect(a, b, blend=)` | SDF Grid Boolean (+ Fillet) | Booleans on fields; `blend > 0` is a smooth (polynomial smooth-min) join over about that distance. |
| `sdf_offset(s, d)` | SDF Grid Offset | Grow (`d > 0`) or shrink. |
| `sdf_shell(s, t)` | (Solidify on a volume) | Hollow: a wall of thickness `t` inside the surface. |
| `sdf_smooth(s, r)` | SDF Grid Mean | Mean filter over radius `r`: rounds edges and removes features smaller than about `r`. |
| `sdf_displace(s, strength, texture="noise", scale=, octaves=, roughness=, feature=, midlevel=0.5, seed=)`, `sdf_displace(s, expr="...", bound=)` | Displacement of the field | Grows the solid by `strength * (texture - midlevel)`, or by a script expression of `x y z` (`bound` = the largest growth the expression gives, used for the grid size). |
| `to_mesh(s, voxel=0.3, threshold=0.1, adaptivity=0, fine=, detail=, crumbs=)` | Mesh / Points to SDF Grid + Grid to Mesh | **`detail=0.01` lets the mesh adapt:** cubes of `voxel` where the body is calm, halved down to `detail` where the field bends (thin walls, edges, holes, tight curves, relief of a formula); (`crumbs=0.03`, also without `detail`, drops loose pieces smaller than 0.03 that strong relief leaves beside the body, and sealed cavities with less volume than a cube of that side, however long: the slits between blocks); one closed mesh with one vertex for each sheet of the surface in a cube. Bodies only (`sdf_cones`, `sdf_plates` and what grows on them); works together with `fine=`. Meshes the level `threshold` of the field (Blender's default 0.1: the surface sits 0.1 outside the shape; `threshold=0` is the shape itself) with surface nets on one voxel grid: Blender's Voxel Size 0.3 by default (coarse on parts of a few units); `voxel="auto"` (or `0`), recommended for small parts, picks about 1/96 of the largest side, finer for thin parts and walls, and is used anyway where 0.3 would leave the shape empty or in pieces (a part under 0.6 across or a shell wall under 0.3). The note gives the voxel and how many span the smallest part, and says when that is under 12. The result is always a closed 2-manifold, checked for self-intersection; `adaptivity` 0..1 decimates (QEM edge collapse down to `1 - 0.9 * adaptivity` of the faces). Faces are tagged `sdf`. `fine=(x0,y0,z0, x1,y1,z1, voxel)`, or a list of them, gives a box of a body (`sdf_cones` and what grows on it) a smaller voxel: the face of an animal with wide wings. The steps grow back by a tenth each, and the slab in front of, beside and above the box gets the fine steps on one axis too. |
| `offset(part, d, join="round"\|"miter"\|"chamfer", segments=8, voxel=, adaptivity=0.8)`, `part \| offset(d)` | (Volume offset) | Grow or shrink a closed part by a distance: outward offsets round convex edges with radius `d`, inward ones round concave edges. A convex part (and no `voxel=`) is offset exactly: its faces move out and stay single faces; `round` adds edge strips and corner patches with `segments` facets per 90 degrees, every vertex exactly at distance `d` (a 2-cube grown by 0.2: 614 faces, within 0.003 of the true rounded cube, ~7 ms); `miter` extends the moved faces until they meet (6 faces for a box); `chamfer` cuts flat bevels; shrinking is the intersection of the moved face planes. Any other part goes through the distance field at a voxel size that resolves `d`, then flat regions are merged by `adaptivity` (0 keeps the voxel mesh; an L-shaped part grown by 0.2: 14k faces at the default, 51k at 0, both within 0.007); `miter` and `chamfer` need a convex part. A part thinner than `2|d|` everywhere is refused. |

Part leaves are exact within a band wide enough for every offset, blend and displacement above them (closest points near the surface, propagated outward), with signs from exact crossing parity; voxel meshing rounds edges sharper than the voxel.

```text
_a  = sphere(1)
_b  = sphere(0.7, at=(1, 0, 0))
pod = sdf(_a) | sdf_union(_b, blend=0.3) | sdf_shell(0.05) | to_mesh(voxel=0.03, threshold=0)
rock = sdf(icosphere(1, subdivs=3)) | sdf_displace(0.3, "noise", scale=2, seed=4) | to_mesh(voxel="auto", threshold=0)
fat = box(1, 0.6, 0.4) | offset(0.1)
```

### Animal bodies

One skin for the whole animal, a mouth that opens and eyes that shut. A worked example stands in the skill `marmor-animals`; `marmor spec --topic sculpt` has the short form.

| Function | What it does |
|---|---|
| `sdf_cones(rows, blend=0, mirror="x")` | A field of round cones melted in turn. Rows `(x0,y0,z0,r0, x1,y1,z1,r1[, blend[, squash[, 1 \| -1]]])`: `blend` = length of the melt, `squash` = narrower in x, `-1` = cut out |
| `sdf_plates(outline \| [outlines], t, taper=0, mirror=)` | Flat pieces `t` thick from 3D corners in order; `taper` thins them to the rim |
| `sdf_hulls([corners] \| [[corners], ...], round=0, mirror=)` | Bodies with flat faces: each is the convex hull of its corners, 4 or more. `round` is the radius of all edges; the faces stay where the corners put them |
| `sdf_mouth(s, hinge=, front=, up=, open=30, corner=, lip=, round=, wall=, roof=, floor=, bowl=, soft=, upper=, lower=, skin=, neck=, side=, plain=)` | Cuts a mouth. The body is meshed open and handed over shut with the vertex group `jaw`. `neck=(a, b)`: the jaw ends between the depths a and b under its lip; needed for every animal whose neck or legs hang below the head. `side=(a, b)`: the same sideways from the middle of the head, for wings and wide shoulders. `upper`, `lower`: the lines of the lips from the side, rows (way from the hinge, height). Last step before `to_mesh` |
| `eyelids(head, at=, r=, look=, corner=, width=, height=, point=, reach=, meet=, names=, rest=, segs=, rows=)` | The ring of skin round an eyeball, grown out of the field `head`, with the weights of its two lids |
| `feather(length, (front, rear), tip=0.5, quill=0.12, down=0.12, barbs=110, lean=1, splits=3, bend=0, shaft=, seed=)` | One flat feather, barb by barb, from x = 0 along x with the front vane at +y; tags `vane_front`, `vane_rear`, `down`, `shaft`. For a cut-out strip of `trim_sheet` |
| `feather_row([(x,y,z, dx,dy,dz, length, width), ...], count, sheet=, strip=, under=, up=, cup=, droop=, roll=, stack=, segs=(5,2), taper=(0.5,1), vary=0.03, bones=[...], tint=, seed=)` | `count` feather cards between the keys, from the body to the tip of the wing. `up` is the side they show: one direction, or a list with one for each key where the row lies on a curved body. `strip` is a name, `(name, u0, u1)` or a list taken in turn; `under` a second card seen from below; the `bones` stand at even steps along the row, and each feather hangs stiffly between two |
| `eyelid_bones(same eye, names=, parent="head")` | The two bones as rows for `armature(bones=)`. The log names the angle that shuts each about its own x axis |

**Formulas** in `sdf_displace(s, expr=, bound=)` and `paint(expr=)` are one value, or named steps before it separated by `;`. They read the point `x y z` (in a field also its value `d`, in paint also the normal `nx ny nz` and the occlusion `ao`) and the numbers, lists, fields and texts of the script by name. A text is another formula, read in place.

| In a formula | Value |
|---|---|
| `bump(v, width)`, `smoothstep(from, to, v)`, `mix(a, b, share)`, `clamp(v[, lo, hi])` | Soft hill, soft step, blend, limit |
| `noise(x,y,z)`, `mottle(x,y,z[, seed[, octaves]])`, `folds(x,y,z[, seed])` | Noise 0 to 1 (0.5 on average), blotches 0 to 1, creases 0 to 1 |
| `cells(x,y,z[, seed])`, `cell_id(x,y,z[, seed])` | Scales: 0 in the groove, up to about 0.6 in the middle; a random number for each |
| `ridges(u,v[, pu, pv[, seed[, bend]]])` | Ridges about 1 wide that run along v, 0 in the furrow to 1 on the crest. They fork, join and run out: bark, wrinkled skin, wind ripples. `bend` (radians, 0.25) is how far they wander. The pattern repeats after `pu` and `pv` (0: never) |
| `tiled(u,v[, pu, pv[, seed[, octaves]]])` | Noise 0 to 1 (0.5 on average) that repeats after the whole numbers `pu` and `pv`: for `tile_sheet`, and for bending, multiplying and adding other patterns there |
| `facets(u, v, LIST[, pu, pv])`, `facet_id(u, v, LIST[, pu, pv])` | Bodies with flat broken faces as a height: rock walls, rubble, paving, broken masonry. Rows `(u0, v0, u1, v1, a, b, c[, a, b, c, ...])`: a rectangle and its planes `c + a*du + b*dv`, counted from the middle of the rectangle. Each body is the lowest of its planes, the highest body shows; -1000000 where none stands, so write `max(0, facets(...))`. `facet_id` is a number 0 to 1 per body (-1 for none), for a tint of its own. Bend `u` and `v` with noise for ragged edges. With `pu`, `pv` the whole list repeats. Hundreds of rows stay quick |
| `table(v, LIST)`, `polygon(u, v, LIST)` | Smooth curve through rows (v, value); signed distance to an outline |
| `side_u(LIST)`, `side_v(LIST)` | How far the point lies beside the nearest limb of `near(LIST)`, in two directions that run along with the limb and do not jump at its joints. With `along` (rows with a way) they are coordinates that follow roots, branches and tentacles in any direction: long bark folds are `mottle(side_u(L)*6, side_v(L)*6, along(L)*0.5)` |
| `near(LIST)`, `along(LIST)`, `strokes(LIST)` | Distance to the nearest segment (rows of `sdf_cones` with nine numbers work too), the way along it (0 to 1; with rows `x0,y0,z0, x1,y1,z1, r0,r1, way0,way1` from `way0` to `way1`, so that rings and wrinkles run on over a whole limb), soft strokes added up |
| `at(FIELD[, x, y, z])` | The value of a distance field: how deep inside or how far outside |
| `sum(v for a, b in LIST)`, `min(...)`, `max(...)` | One shape or stripe per row |

What several layers of paint ask for at one point is worked out once.

### Mesh operations

Pipe ops that also work as functions (`dual_mesh(part)`, `scale_elements(part, "top", 0.5)`).

| Op | Blender node | What it does |
| --- | --- | --- |
| `dual_mesh()` | Dual Mesh | One vertex per face (its centroid) and one face per vertex, joining the faces around it in order. A closed part stays closed with the same genus (a cube becomes an octahedron); on an open surface boundary vertices make no face (Keep Boundaries off). Dual faces are generally not planar. Faces are tagged `dual`. |
| `scale_elements(sel="all", factor=1, domain="faces"\|"edges", axis=)` | Scale Elements | Each connected group of selected faces (or edges; by default every face, as Blender's Selection) scales by `factor` (> 0, Blender's default 1) about the mean of its vertices; `axis="x"\|"y"\|"z"\|(x,y,z)` scales along one direction only (Single Axis). The result is checked: a scale that makes the part pass through itself is refused. |
| `flip_faces(sel=)` | Flip Faces | Reverses the winding of an open surface: every connected piece holding a selected face flips as a whole (a piece must stay consistently wound). Solids are refused, since their faces always point outward. |
| `split_edges(sel)` | Split Edges | Cuts the part along the selected edges only (`edge_split(angle)` splits by angle); the result is an open surface. |

```text
hex  = icosphere(1, subdivs=2) | dual_mesh()
taper = box(2, 2, 1) | scale_elements("top", 0.5)
panel = plane(2) | flip_faces()
```

## Attributes

Named per-element data stored on a part (Blender's attributes; `marmor spec --topic attributes`). Writing or removing a layer never moves a vertex. Layers are listed in the part line (`attrs: w(point float)`), saved with the part and carried through every later operation.

| Operation | Blender equivalent | What it does |
| --- | --- | --- |
| `attr("name", value \| expr="...", domain="point"\|"edge"\|"face"\|"corner", type="float"\|"int"\|"bool"\|"vec3"\|"color", sel=)` | Store Named Attribute, Attribute panel | Writes a constant (number = float, `true`/`false` = bool, `(x,y,z)` = vec3, `(r,g,b,a)` = color) or a per-element expression on the selected elements (all by default; the others keep their values, 0 when the layer is new). In the expression `x y z` are the element centre, `nx ny nz` its normal, `index` its index; every script variable and every other attribute (by name) can be read, and the built-in fields below. `on="face"` evaluates the expression on another domain and brings the values over by Blender's interpolation (Evaluate on Domain). `path_to="selector"` binds Blender's Shortest Edge Paths toward the selected vertices: `path_cost` (total cost; 1 per edge, or the edge length with `path_cost="length"`) and `path_next` (next vertex index). An existing layer keeps its domain and type unless they are given; a different domain or type for an existing name is an error. The values are computed where `attr` stands in the pipe and then carried by every later operation, so `attr` is also Capture Attribute. |
| `attr_remove("name")` | Remove Attribute | Deletes a layer. |
| `"attr:w>0.5"`, `"attr:flag"`, `"attr:id=3"` | Select by attribute | In any face, edge or vertex selector (`>`, `>=`, `<`, `<=`, `=`; no test = non-zero; vectors compare by length). A layer on another domain is averaged onto the selector's elements. |
| reading in expressions | Named Attribute node | `displace(1, expr="w*0.2", direction="z")`, `set_position(offset="(0,0,w)")`: per-vertex expressions see point values; edge, face and corner layers are averaged onto points. |
| `vgroup("name", weight=1, sel=, falloff=r, falloff_type=, connected=, mode="replace"\|"add"\|"subtract", expr=)` | Vertex group Assign / Add / Subtract | Creates the group if needed (a float point layer listed as `name(vgroup)`, weights `0..1`) and writes `weight` (times the expression value with `expr=`, times the proportional falloff with `falloff=`) on the selected vertices (all by default), which become members. As in Blender, membership is kept apart from the weight (a hidden bool layer `name!m`): a vertex assigned weight 0 is in the group, one never assigned is not (and reads 0). `"subtract"` removes members that reach 0 and ignores non-members; `"add"` clamps at 1. Through topology changes a new vertex is a member when any vertex it is interpolated from was one. The expression of `vgroup` and of `attr` may also be a formula in the language of `paint(expr=)` (statements with `;`, `at(FIELD)`, `near`, `along`, `strokes`, `polygon`, `table`, `mottle`, `folds`, `cells`, names of other formula texts): `vgroup("wing", expr="smoothstep(0.4, 2.6, at(flesh))")` weighs each point by its distance from the body. |
| `vgroup_remove("name")` | Remove vertex group | No name: every group. |
| `vgroup_normalize("name")`, `vgroup_normalize(lock=)` | Normalize, Normalize All | Scale the members so the largest weight is 1; without a name, scale each vertex's weights over all groups to sum to 1 (a vertex in one group gets 1; `lock="g"` keeps that group's weight and scales the others into the rest, Blender's Lock Active). |
| `vgroup_invert("name", add=true, remove=true)` | Invert (Add Weights, Remove Weights) | Members: `w = 1 - w`, leaving when the result is 0 with `remove`; with `add` every non-member joins at 1. |
| `vgroup_smooth("name", factor=0.5, repeat=1, expand=0)` | Smooth | Each pass moves every weight `factor` of the way to the mean of its edge neighbours (non-members count as 0; `expand > 0` grows, `< 0` shrinks, Blender's rule); vertices ending above 0 are members, the others leave. |
| `vgroup_levels("name", offset=0, gain=1)` | Levels | Members: `w = (w + offset) * gain`, clamped to `0..1`. |
| `vgroup_clean("name", limit=0, keep_single=false)` | Clean | Members with weight at or below `limit` leave the group (`keep_single`: not a vertex's last group). |
| `vgroup_quantize("name", steps=4)` | Quantize | Member weights rounded to `steps` levels (`floor(w*steps + 0.5) / steps`). |
| `vgroup_mirror("name", axis="x", flip_names=true, all_groups=)` | Mirror Vertex Group | Every pair of mirror vertices (through the origin) swaps weight and membership; vertices on the plane stay. With `flip_names` a group with a left/right counterpart (`arm.L` / `arm.R`, `_l` / `_r`, `Left` / `Right`) then swaps with it; `all_groups` (the default without a name) does every group. |
| `vgroup_limit(4)` | Limit Total | Per vertex, only the `limit` largest group weights are kept; the vertex leaves the other groups. |
| `vgroup_lock("name" \| ["a", "b"], action="lock"\|"unlock"\|"toggle"\|"invert")`, `vgroup_sort(by="name"\|"bone")`, `vgroup_copy("name")` | Vertex group Lock (and Lock / Unlock / Toggle / Invert All), Sort by Name / Bone Hierarchy, Copy Vertex Group | Lock: no name = every group; `toggle` locks all when none is locked, else unlocks all. As in Blender, a locked group keeps its weights under Normalize All (with `lock=`) and Smooth, and `vgroup("name", ...)` (Assign / Remove) refuses it; Levels, Clean, Quantize, Invert, Limit Total and Mirror still change it. Locks follow the part. Sort: Blender's natural, case-insensitive order (`g2` before `g10`), or the groups named after the part's bones in depth-first bone order followed by the others as they were. Copy: a copy named `name_copy` (`.001`, `.002` ... when taken) with the weights, membership and lock. Copy to Selected is `vgroup_remove() \| data_transfer(source, data=["vgroups"], mapping="topology")` on the other part. |
| `"vg:name"`, `"vg:name>0.5"` | Select by vertex group | `"vg:name"` selects the members (weight-0 members included); a comparison tests the weight like `attr:`. |
| `vgroup="name"`, `invert_vgroup=true` | Vertex Group field of the deform modifiers | Accepted by `displace`, `set_position`, `cast`, `deform` (bend, twist, taper, stretch, lattice, curve), `smooth_verts`, `laplacian_smooth`, `corrective_smooth`, `inflate`, `relax`, `sharpen`, `warp`, `wave`, `shrinkwrap`, `hook`, `mesh_deform`, `surface_deform`, `laplacian_deform`: each vertex moves `w` times as far as the op alone would move it (`1 - w` inverted); the result is checked like any deform. Needs `subdivs=0` (subdivide first). |
| `crease("edge sel", c)`, `crease(verts="sel", c)` (layers `crease_edge`, `crease_vert`; `attr` writes the same) | Edge Crease, Vertex Crease | Honoured by `subsurf`: Blender's semi-sharp creases (sharpness `10*c^2`, one level less per subdivision level; `1` stays sharp at every level). Vertex positions match Blender 5.1's default modifier (`use_limit_surface=True`: semi-sharp creases are refined until used up, then the limit masks apply), except at a corner of an open surface touching one face, where Blender's approximate corner patch differs by about 0.2% of the face size; `subsurf(n, limit_surface=false)` matches `use_limit_surface=False`. |
| `bevel_weight("edge sel", w)`, `bevel_weight(verts="sel", w)` (layers `bevel_weight_edge`, `bevel_weight_vert`) | Edge / Vertex Bevel Weight | Read by `bevel(sel, width, limit="weight")`: only edges with a weight above 0 are bevelled, each at `width x` its own weight, in one call (Blender's Limit Method = Weight; corners where different widths meet as in Blender). With `affect="vertices"` the vertex weights are read the same way. `edge_weight="name"` / `vertex_weight="name"` read another float attribute instead (Blender's Edge Weight / Vertex Weight; e.g. one written by `attr("wear", 0.5, domain="edge", sel=...)`). `bevel(sel, width, limit="vgroup", vgroup="g", invert_vgroup=)` (Limit Method = Vertex Group): an edge is bevelled when both its vertices weigh at least 0.5 (inverted weights with `invert_vgroup=true`), at the full width; a vertex (`affect="vertices"`) when it weighs at least 0.5, at `width x` its weight. With either limit the weights alone choose the edges (`angle=0` unless given). Edges of one face side are `boundary(front)`; the edge two sides share is `boundary(top) and boundary(front)`. |
| `bevel(sel, width, limit="none"\|"angle"\|"weight"\|"vgroup", vgroup=, invert_vgroup=)` | Bevel modifier Limit Method | `"angle"` = `angle=30` unless given; `"weight"` reads the bevel weights (see above); `"vgroup"` bevels the selected edges whose two vertices weigh at least 0.5 at the full width, or with `affect="vertices"` the vertices weighing at least 0.5 at width x weight (`invert_vgroup=true` chooses by the inverted weights), as Blender 5.1. |
| `mask("group", invert=false, threshold=0, smooth=false)`, `mask(sel="...")`, `mask(bones=[...])` | Mask modifier (Vertex Group and Armature modes) | Keeps the faces whose vertices all weigh more than `threshold` (or are all selected); unused vertices go; a solid that opens becomes an open surface. `smooth=true` (vertex group only) is Blender's Smooth: a face across the threshold is cut where the weight crosses it (linear along each edge), one face per run of kept corners. |
| `vweight_edit("g", falloff_type="linear"\|"sharp"\|"smooth"\|"root"\|"sphere"\|"step"\|"random", invert_falloff=, default_weight=0, add=false, add_threshold=0.01, remove=false, remove_threshold=0.01, normalize=false, factor=1, mask_vgroup=, invert_mask_vgroup=, sel=, seed=)` | Vertex Weight Edit | Maps each member's weight through the falloff curve (`normalize`: members' range first stretched to `0..1`) and mixes it with the old weight by `factor` x mask weight (Blender's rule: the falloff applies when it is not linear or `invert_falloff` is set). Non-members take `default_weight` and join only with `add` when the new weight is at least `add_threshold`; with `remove`, members at or below `remove_threshold` leave. |
| `vweight_mix("a", "b", mix_mode="set"\|"add"\|"sub"\|"mul"\|"div"\|"diff"\|"avg"\|"min"\|"max", mix_set="and"\|"all"\|"a"\|"b"\|"or", default_a=0, default_b=0, invert_a=, invert_b=, factor=1, mask_vgroup=, sel=, normalize=)` | Vertex Weight Mix | `a = a (op) b` on the vertex set chosen by membership (default `"and"`, the vertices in both groups, as Blender) (non-members use the group's default; `invert_a/b` use `1 - w`), mixed by the influence, clamped to `0..1`; every processed vertex joins `a`. `div` by less than `1e-6` uses `1e-6` (Blender). Without `"b"`, `default_b` everywhere. |
| `vweight_proximity("g", target=part \| (x,y,z), mode="object"\|"geometry", proximity=["vertex","edge","face"], min=0, max=1, falloff_type=, invert_falloff=, factor=, mask_vgroup=, sel=, origin=, normalize=)` | Vertex Weight Proximity | Default `"object"`, as Blender. `"geometry"`: each vertex's distance to the target part's nearest vertex / edge / face (default vertex, as Blender; a point target = distance to the point). `"object"`: one distance between the two object origins for every vertex (this part's `origin=`, default its part origin; a part target's part origin). Mapped so `min` gives 0 and `max` gives 1 (`min > max` inverts, `min = max` is a step), then through the falloff. Only members of the group change, as in Blender. |
| `data_transfer(source, data=["vgroups", "colors", "attrs", "crease", "bevel_weight", "sharp", "seam", "uvs", "normals"], mapping=, vert_mapping=, edge_mapping=, loop_mapping=, face_mapping=, mix_mode=, mix_factor=1, max_distance=, ray_radius=0, vgroup=, invert_vgroup=)` | Data Transfer modifier | Copies the source part's data onto this part with Blender's mappings: `vert_mapping` `"topology"\|"nearest"\|"edge_nearest"\|"edgeinterp_nearest"\|"poly_nearest"\|"polyinterp_nearest"\|"polyinterp_vnorproj"`; `edge_mapping` `"topology"\|"vert_nearest"\|"nearest"\|"poly_nearest"\|"edgeinterp_vnorproj"`; `loop_mapping` (face corners: UVs, corner colours, custom normals) `"topology"\|"nearest_normal"\|"nearest_polynor"\|"nearest_poly"\|"polyinterp_nearest"\|"polyinterp_lnorproj"`; `face_mapping` `"topology"\|"nearest"\|"normal"\|"polyinterp_pnorproj"`. `mapping=` sets all four at once (`"nearest"`: nearest vertex / edge of the nearest face / nearest corner of the nearest face / nearest face, the default; `"nearest_face_interpolated"`; `"topology"`). `mix_mode` `"replace"\|"above_threshold"\|"below_threshold"\|"mix"\|"add"\|"sub"\|"mul"` with `mix_factor` (the threshold for the threshold modes) follow Blender per data type (vertex groups and floats: factor x op(dst, src) + (1 - factor) x dst; colours pre-multiplied; normals slerped; UVs interpolate by the factor; creases and bevel weights are copied as Blender does); `vgroup=` scales the factor per vertex. `max_distance` drops sources farther away (the target keeps its value; the note counts elements without a source), `ray_radius` widens the projected mappings' rays. Vertex groups keep Blender's membership (a target vertex joins when a member source contributes). Custom normals: the source's corner normals (custom or shading) become the target's custom normals, one per smooth fan. UV islands follow the source's seams. |
| `vcolor("name", (r,g,b[,a]) \| expr="(x, 0.5, 1-z)", sel=, domain="point"\|"corner")` | Color Attributes (Vertex / Face Corner, paint) | A colour layer in display sRGB `0..1` (a new layer starts white; the expression gives `(r, g, b)` or `(r, g, b, a)` per element). The first colour layer, or the one named `active`, is the active one: `.glb` writes it as `COLOR_0` (converted to linear) and the preview renderer shows it, multiplied by the material colour when the face has one. |
| `vcolor_rotate("face sel", ccw=false, name=)`, `vcolor_reverse("face sel", name=)`, `vcolor_convert("name", domain="point"\|"corner", type="float"\|"byte")` | Rotate Colors, Reverse Colors, Convert Color Attribute | Rotate: on the selected faces (default all) each corner takes the colour of the corner before it (`ccw=true`: after it); Reverse: the corner order of the colours is reversed. Both act on face-corner colours of the active layer (or `name=`); a point layer is left as it is, as in Blender. Convert: point to corner copies; corner to point averages each vertex's corners in linear light (float) or as sRGB bytes rounded down (byte), as Blender; `type="byte"` rounds every channel to 1/255. |
| `face_set("face sel", id)`, `face_set(by="loose_parts"\|"materials"\|"normals"\|"uv_seams"\|"creases"\|"sharp_edges"\|"bevel_weight"\|"face_set_boundaries", threshold=0.5)` | Face Sets (Sculpt), Init Face Sets | The int face layer `face_set`: the selected faces get `id`. `by=` is Blender's Init Face Sets, ported from `sculpt_face_set.cc`: faces are visited in order and each one not yet reached starts a new set (1, 2, ...) that floods across every edge passing the mode's test. Loose parts: any edge; materials: each face gets its material index + 1; normals: `\|n_a . n_b\| > threshold` with Blender's single-precision face normals; UV seams, sharp edges: an unmarked edge; creases, bevel weight: an edge weight below `threshold`; face set boundaries: both faces had the same set. `threshold=` (0..1) is read by normals, creases and bevel weight only. Equal to Blender 5.1 in all eight modes on the test mesh. `face_set(masked=true)` is Face Sets Create MASKED: the faces with any vertex mask above 0.5 go to a new set, one above the largest (a part without face sets counts as all set 1, as in Blender, so they become set 2). Select with `"attr:face_set=2"`. |
| `face_set_edit("grow"\|"shrink"\|"delete_geometry", active_face_set=1)` | Face Set Edit (Sculpt) | Blender's Face Set Edit. Grow: every face sharing a vertex with a face of the set joins it. Shrink: every face of the set that shares a vertex with a face outside it takes that face's set (the last one found, as Blender). Delete geometry: the faces of the set go, with the edges and vertices only they used; a solid becomes a surface. Where Blender cancels (no face sets for grow / shrink; one face set or none for delete) the part is left as it is and a note says so. Fair positions / tangency are not available yet. Equal to Blender 5.1 on the test mesh. |
| `sculpt_mask("sel", value=1, falloff=r, falloff_type=, connected=)` | Sculpt Mask | The float point layer `sculpt_mask` (`0..1`), blended in by the proportional falloff. Select with `"attr:sculpt_mask>0.5"`; deformers take it as `vgroup="sculpt_mask"`. |
| `mask_filter("smooth"\|"sharpen"\|"grow"\|"shrink"\|"contrast_increase"\|"contrast_decrease", iterations=1, auto_iteration_count=true)` | Mask Filter (Sculpt) | Blender's Mask Filter on the `sculpt_mask` layer, ported from `sculpt_filter_mask.cc` (single precision, same order: bit for bit equal to Blender 5.1 on the test sphere). Smooth moves each vertex halfway to its neighbours' average; Sharpen adds half the difference plus 0.05 away from 0.5; Grow / Shrink take the largest / smallest of the vertex and its neighbours; the contrast filters scale around 0.5 by 1/0.9 and 1.1. Every vertex reads the previous iteration's mask. As in Blender, Auto Iteration Count is on by default and runs vertices/50000 + 1 iterations, ignoring `iterations=` (a note says so); `auto_iteration_count=false` uses `iterations=` (1..100). A part without a mask starts at 0. |
| `mask_from_cavity(mix_mode="mix"\|"multiply"\|"divide"\|"add"\|"subtract", mix_factor=1, factor=0.5, blur_steps=2, invert=false, use_curve=, curve=[(x, y[, "vector"\|"auto_clamped"]), ...], curve_extend="horizontal"\|"extrapolated")` | Mask From Cavity (Sculpt; Blender 5.1's replacement for Dirty Mask) | Blender's Mask From Cavity, ported from `sculpt_ops.cc` and the cavity auto-masking of `sculpt_automasking.cc`, single precision in Blender's order. Per vertex, a walk over `blur_steps + 1` rings of neighbours compares the mean position of everything reached with the mean of the inner rings along their mean normal; divided by the mean distance and scaled by `factor * 50` around 0.5 it gives the new mask (1 in hollows, 0 on ridges; `invert=true` swaps). `curve=` (or `use_curve=true`, which starts from Blender's straight default curve) remaps it through Blender's curve mapping. The new mask then combines with the old one by `mix_mode` (divide gives 0 where the new value is at most 1e-5), is clamped to 0..1, and the old mask moves towards it by `mix_factor` (0..5; above 1 it overshoots, as in Blender). A part without a mask starts at 0. Bit for bit equal to Blender 5.1 on the test mesh in 11 cases. |
| `mask_from_boundary(boundary_mode="mesh"\|"face_sets", propagation_steps=1, mix_mode="mix", mix_factor=1)` | Mask From Boundary (Sculpt) | Blender's Mask From Boundary: 1 on vertices of open edges (`mesh`) or between face sets (`face_sets`; none on a part without face sets), `(1 - d / steps)^2` on the vertices `d` rings away within `propagation_steps` (1..20), 0 elsewhere; mixed into the old mask as `mask_from_cavity` does. Bit for bit equal to Blender 5.1 on the test mesh in 6 cases. |
| `mask_by_color(vertex=(x, y, z) \| index, threshold=0.35, contiguous=false, invert=false, preserve_previous_mask=false, layer=)` | Mask by Color (Sculpt) | Blender's Mask by Color, ported from `sculpt_ops.cc`. The colour of the picked vertex (the nearest to the point, or the index) is compared with every vertex's colour in the active colour layer (or `layer=`), read in scene linear as Blender does: Marmor keeps colours in display sRGB and converts them once (corner colours are converted, then averaged per vertex). The difference is the colour distance / sqrt(3): below `threshold - 0.25` the mask is 1, at `threshold` and above 0, a ramp between. `contiguous=true` floods outward from the picked vertex through vertices within the threshold; `invert` swaps; `preserve_previous_mask` keeps the larger of the old and new mask (the smaller when inverted). A part without a colour layer counts as white (Blender's new layer), with a note. Equal to Blender 5.1 within 4e-7 in 20 cases. |
| `mask_init(mode="random_per_vertex"\|"random_per_face_set"\|"random_per_loose_part", seed=0)` | Init Mask (Sculpt: Random per Vertex / Face Set / Loose Part) | Blender's Init Mask, ported from `sculpt_mask_init.cc`: each vertex gets Blender's hash of (its index / the largest face set of its faces / its loose part) + `seed`, scaled to 0..1. Blender seeds with its clock, so its result changes with every click; here the seed is given, and the same seed gives Blender's values bit for bit (4 cases). A part without face sets counts as all set 1. |
| `mask_extract(threshold=0.5, add_boundary_loop=true, smooth_iterations=4, apply_shrinkwrap=true, add_solidify=true, thickness=0.01, offset=-1)` | Mask Extract (Sculpt) | Blender's Mask Extract, ported from `sculpt_mask_extract.cc`; the result replaces the part (name it to keep both: `shell = body \| mask_extract()`). The faces whose every vertex has mask >= `threshold` are kept; `add_boundary_loop` extrudes their open rim once; `smooth_iterations` smooths the inner vertices three times and the rim once per iteration; `apply_shrinkwrap` pulls every vertex back onto the nearest point of the source; `add_solidify` thickens it (Solidify Simple). Blender's own Offset setting has no effect (the operator looks for its modifier under the wrong name), so Blender always solidifies with offset -1, inward; that is the default here, and `offset=` gives the value you asked for. The mask and face sets are not carried. Equal to Blender 5.1 within 6e-7 in 5 cases, before and after the solidify (in one of them Marmor refuses the solidified shell, see below). Where the source has two equally near points (a vertex on a plane of symmetry) the shrinkwrap may pick the other one. Marmor refuses a solidified shell that passes through itself, where Blender keeps it. |
| `face_set_extract(id, add_solidify=true, apply_shrinkwrap=true, thickness=0.01, offset=-1, add_boundary_loop=false, smooth_iterations=0)` | Face Set Extract (Sculpt) | `mask_extract` on the faces of face set `id` (also `active_face_set=`), with Blender's fixed settings for this operator: no boundary loop, no smoothing. |
| `mask_slice(threshold=0.5, fill_holes=true, side="unmasked"\|"masked")` | Mask Slice, Slice to New Object (Sculpt) | Blender's Mask Slice: the faces whose every vertex has mask >= `threshold` are deleted (`side="masked"` keeps only those instead, the part Slice to New Object makes). `fill_holes` closes each hole with Blender's edge-net fill and triangulates it (Beauty), then makes the normals consistent, giving Blender's faces in Blender's order. The unmasked side keeps its mask; its fill triangles go to a new face set, one above the largest (the masked side's fill has none). Equal to Blender 5.1 face for face, both sides, in 4 cases. |
| `sculpt_expand(from=(x,y,z), to=(x,y,z), target="mask"\|"face_sets", falloff_type="geodesic"\|"topology"\|"topology_diagonals"\|"normals"\|"spherical"\|"boundary_topology"\|"boundary_face_set"\|"active_face_set", invert=false, use_mask_preserve=false, use_falloff_gradient=false, use_modify_active=false, use_auto_mask=false, normal_falloff_smooth=2, symmetry="x", face_set=id)` | Expand (Sculpt: Expand Mask, Expand Face Set) | Blender's Expand, ported from `sculpt_expand.cc`. Blender's is modal: it starts at the vertex under the cursor and, as the mouse moves, enables everything whose falloff from the start is below the falloff of the vertex under the cursor. Here `from=` and `to=` are those two vertices (the nearest to each point); without `to=` everything is enabled, as Blender with the cursor off the mesh. The falloffs are Blender's: geodesic distance, edge hops, hops through faces, normals (300 edge sensitivity, `normal_falloff_smooth` blur steps), straight distance, hops from the open boundary (a start on an open boundary always uses it, as in Blender), and the boundary of the active face set (outside it, or inside with `active_face_set`). Target mask: 1 on enabled vertices, 0 elsewhere (`use_falloff_gradient`: 1 at the start falling to 0 at the end; `invert` swaps; `use_mask_preserve` keeps the larger of the old and new mask, the smaller when inverted; `use_auto_mask` fills the mask with 1 first when anything is already masked, which is what Blender's code does whatever its tooltip says). Target face sets: enabled faces (by the average falloff of their vertices) go to a new set, max + 1 (`use_modify_active`: the active set grows instead, after its faces took a neighbouring set; `use_mask_preserve` adds the new id to the old one, as Blender). The active face set is the set of the face nearest `from=`, or `face_set=id`. Other loose parts are left alone for the topological falloffs. `symmetry="x"` adds the mirrored start vertices (the mesh's own symmetry in Blender, off here by default). The modal keys (loop count, recursion, snapping, moving the origin, texture distortion, the brush gradient, the pivot) have no script form. Checked against Blender 5.1 on 18 cases: masks equal (gradients within 5e-7), face sets equal. |
| `shape_key("name", from=part[, key="k"] \| expr="(x, y, z)" \| offset="(dx, dy, dz)" \| mix=[("k", value), ...], sel=, relative_to=, frame=, vgroup=, slider_min=0, slider_max=1, mute=false, interpolation=)` | Shape Keys, Relative To, absolute key frames, Vertex Group, Range Min / Max, Mute, Interpolation, Join as Shapes, Transfer Shape Key, New Shape from Mix, Apply Modifier as Shape Key | Stores each vertex's offset from the current positions (the basis) as a vec3 point layer listed as `name(shape key)`: from another part with the same vertices (Join as Shapes; a part built from this one by deformers or modifiers that keep the vertices is Apply Modifier as Shape Key), the offsets of that part's key `key=` (Transfer Shape Key, Offset mode), a new-position expression, an offset expression, or `mix=` (New Shape from Mix: the key is the mix `shape_mix` would give with those values). `sel=` keeps the key to the selected vertices. Keys turn with mirrored and arrayed copies and are written to `.glb` as morph targets (`POSITION` and `NORMAL` deltas; mesh `weights` 0 and `extras.targetNames`, which Blender reads back as shape keys; a key that moves few points holds only those, as sparse accessors) and to USD as blend shapes. [Clips](#animation-clips) move them, and `game_ready()` keeps them on every level; muted keys stay out of files. `relative_to="key"` makes the key relative to another key (Blender's Relative To: `shape_mix` adds value x (key - that key); `"basis"` resets it); `frame=` places the key for absolute evaluation; `vgroup="g"` scales the key by the group's weights; `slider_min` / `slider_max` (Range Min / Max, -10..10) bound its value; `mute=true` leaves it out of mixes; `interpolation="linear"\|"cardinal"\|"catmull_rom"\|"bspline"` is how absolute evaluation moves into the key. Without a new shape, `shape_key("name", ...)` changes those settings of an existing key. The settings follow the part. |
| `armature(bones=[("name", head, tail[, "parent"][, roll]), ...] \| "joints", weights="auto"\|"heat"\|"envelope"\|"capsules"\|"none", falloff=2, envelope=(0.1, 0.05, 0.25), radii=, share=0.33, web=0, keep=)` | Armature, Parent with Automatic / Envelope Weights | Stores the bones with the part (parents listed before children; an optional last number is the roll in degrees, Blender's edit-bone roll; a bone whose head sits on its parent's tail is connected; `"joints"` makes one bone per part that has a `pivot()` / `joint()`, head at the pivot, tail at its children's mean pivot, parented like the parts). `weights="auto"` writes one vertex group per bone: each vertex weighs the bones by `1 / d^falloff` (distance to the bone segment), keeps the four strongest and normalizes them. `weights="heat"` is Blender's With Automatic Weights (bone heat: each bone's heat equilibrium on the cotangent Laplacian, heated by the visible nearest bone, weights below 0.025 dropped; matches Blender 5.1 to 7e-7 on a two-bone bar; on a three-bone L with n-gons at the junction posed results differ by up to 0.014 because Blender triangulates n-gons differently). `weights="envelope"` is With Envelope Weights: each vertex gets Blender's envelope factor per bone (1 inside the capsule whose radius goes from the head to the tail radius, `1 - (d/dist)^2` over the falloff distance, not normalized; `envelope=(head_radius, tail_radius, dist)`, Blender's new-bone defaults). `"none"` only creates the groups (paint them with `vgroup`). Bones follow moves, rotations, scales and mirrors of the whole part. `"capsules"` measures from a round body of `radii` about each bone (0 = the bone holds nothing of this part, as an eyelid for the body), for a trunk much thicker than the legs; `web=` is for skin stretched between bones (wings, webbed feet): what sticks out of the nearest body by more than this length is shared by the distance to each bone, evenly from finger to finger; `keep="jaw"` leaves a group that is there already. |
| `bone("name", roll=, segments=, ...)` | Bone properties (Bendy Bones, Deform, Envelope) | Sets Blender's bone settings: `roll=` (degrees), `connect=`, `deform=`, `envelope=(head_radius, tail_radius, distance)`, `envelope_weight=`, `envelope_multiply=` (Multiply Vertex Group by Envelope), and the Bendy Bones panel: `segments=` (1..32), `mapping="straight"\|"curved"`, `ease=(in, out)`, `roll_in=` / `roll_out=` (degrees), `inherit_end_roll=`, `curve_in=(x, z)` / `curve_out=(x, z)`, `scale_in=(x, y, z)` / `scale_out=`, `scale_easing=`, `handle_start=` / `handle_end=` `"auto"\|"absolute"\|"relative"\|"tangent"` with `handle_start_bone=` / `handle_end_bone=`, `handle_start_scale=(x, y, z)` / `handle_end_scale=` and `handle_start_ease=` / `handle_end_ease=`. A connected joint has one radius: the parent's tail radius is the child's head radius, as in Blender. |
| `pose_bone("name", rot=(rx, ry, rz), loc=, scale=, ...)` | Pose bone transform and Bendy Bones pose values | Sets the bone's pose channel, as Blender's pose bone: location, Euler XYZ rotation (degrees) and scale in the bone's own axes (a connected bone ignores its location), plus `ease=`, `roll_in=`, `roll_out=`, `curve_in=`, `curve_out=`, `scale_in=`, `scale_out=` added to (scales: multiplied with) the bone's rest values. The geometry does not move until `pose()`. |
| `pose()`, `pose("bone", (rx, ry, rz), ...)`, `pose([("bone", (rx, ry, rz)), ...])` | Armature modifier | Blender's Armature modifier with the pose channels: bones posed down the hierarchy, B-bone segments (handles, ease, roll, curve, scale, straight or curved mapping), vertices moved by the groups named after the bones (`vertex_groups=true`) and, with `envelopes=true`, by the bone envelopes where no group moved them; `vgroup=` / `invert_vgroup=` is the modifier's Vertex Group. Linear blend normalized by the summed weight (vertices whose weights sum to 1e-4 or less stay); `preserve_volume=true` blends dual quaternions (Blender's Preserve Volume). Matches Blender 5.1 to 1.1e-6 on nine rigs. Named rotations are extra world-axis rotations about the bone's head (Euler XYZ degrees in its parent's posed frame; a single number is a Z rotation), applied on top of the pose channel. A pose whose result passes through itself is refused; `contact=true` lets it pass, as in a game, where the calf may press into the thigh, and says so in the log. The posed bones become the new rest. `.glb` writes the armature as a glTF skin: one joint node per bone, `JOINTS_0` / `WEIGHTS_0` (four per vertex) and inverse bind matrices; `--scene` files write one skin per skinned part, its joints under a `<part>_armature` node carrying the part's placement. |
| `shape_mix("name", value, "name2", value2, ...)`, `shape_mix([("name", value), ...])`, `shape_mix(time=t, interpolation="linear")` | Shape key Value sliders, Evaluation Time (Relative off) | Moves every vertex to `basis + sum(clamp(value, Range Min, Range Max) x vertex-group weight x (offset - offset of its Relative To key))`, muted keys left out; the keys stay stored, relative to the new positions. A value outside the key's range is clamped (0..1 unless `slider_min` / `slider_max` widen it), as Blender's slider, and the note says so. `time=t` evaluates the keys as Blender's absolute keys: the basis sits at frame 0, the n-th key at frame 10 n (or its `frame=`); the time is clamped to the first and last frame and the shape is blended from the four keys around the segment that holds it (the first and last key repeated at the ends) with Blender's Linear, Cardinal, Catmull-Rom or B-Spline weights. Each key's own `interpolation=` wins; `interpolation=` here sets the basis and every key without one; when the two keys of the segment differ, their weights are blended along the segment, as in Blender. |
| `shape_blend("key", blend=1, add=true, sel=, into=)` | Blend from Shape | Moves the selected vertices of the basis (or of the key `into=`) by `blend x (key - its Relative To key)` (`add=true`) or towards the key by `blend` (`add=false`). As in Blender's edit mode, keys follow an edit of the key they are relative to: every key moves with the basis, and keys relative to `into=` move with it. |
| `shape_propagate(from="key", sel=)` | Propagate to Shapes | The selected vertices of every key and of the basis take their position in `from=` (default the basis). |
| `shape_key_mirror("key")` | Mirror Shape Key | Each vertex takes the key offset of its mirror vertex across x = 0, with x negated (a vertex on the plane negates its own). Pairs are found by position within 1e-5 of the part's size; vertices without a mirror keep their offsets and are counted in the note. Blender's Topology Mirror is not offered. |
| `shape_key_move("key", "top"\|"up"\|"down"\|"bottom"\|index)` | Move Shape Key | Reorders the key list (index 0 = first after the basis). Keys without their own `frame=` take the frame of their new place, as in Blender. |

Built-in fields, readable by name in any per-element expression (`attr(expr=)`, `vcolor(expr=)`, `displace(expr=)`, `set_position`); a stored attribute or a script variable of the same name wins. On a domain where a field is not defined it is computed on its own and interpolated (averages), as a Geometry Nodes field input is. Checked against Blender 5.1's nodes on a bevelled box, a sphere, a cylinder and an L-shaped union joined into one mesh (164 vertices, 306 edges, 150 faces): every value within 1e-6.

| Field | Domains | Blender node |
| --- | --- | --- |
| `island_index`, `island_count` | all | Mesh Island (islands numbered by their lowest vertex) |
| `vertex_count` | point: vertices joined by an edge; face: its corners | Vertex Neighbors, Face Neighbors |
| `face_count` | point: faces using it; edge: faces on it; face: other faces sharing an edge | Vertex, Edge, Face Neighbors |
| `edge_angle`, `edge_angle_signed` | edge | Edge Angle (radians; signed: convex positive; 0 unless the edge has two faces) |
| `edge_length`, `v1`, `v2` | edge | Edge Vertices (positions' distance, vertex indices) |
| `face_area` | face | Face Area |
| `vertex_index`, `face_index`, `index_in_face` | corner | Vertex of Corner, Face of Corner |

```text
ridge = box(2, 2, 1) | bevel("top", 0.2, segs=3) | attr("deg", expr="edge_angle * 180 / pi", domain="edge")
dist = sphere(1) | attr("d", expr="path_cost", path_to="z>0.99", path_cost="length")
```

**Propagation.** Moves, deformers and material changes keep every layer as it is. After an operation that changes the topology each layer is re-sampled from the operation's inputs:

- Point layers: a new vertex on the old surface is interpolated on the face it lies on (mean value coordinates inside a face, linear along an edge) — split faces, knife and bisect cuts, bevel and inset rims, boolean seams. Vertices of moved copies (mirror, symmetrize, array, extrude caps) take the value of the matching corner of the face they were copied from. Vertices moved off the old surface (smoothing, offsets, round bevel profiles) take the value of the nearest point of their source face; vertices with no source take their nearest neighbour's value (with a note).
- Edge layers: an edge lying on an old edge keeps its value; new edges get 0.
- Face layers: copied from the face each new face came from. Corner layers: interpolated inside that face.
- Int and bool layers are never blended (nearest value).
- Booleans: each operand's layers go onto the faces taken from it; where an operand lacks a layer the value is 0.
- `subsurf` / `subdivide`: Blender's bilinear rule (edge points average their edge, face points their face; edge values pass to both halves of a split edge).
- When an operation reverses a face's winding (mirroring, orientation repair), its corner layers are reversed with it.
- An operation that keeps the vertex numbering while splitting faces (a deformer that split a folded face, `pose`, `shape_mix`) carries every layer by index.
- Shape keys are vectors: on mirrored and arrayed copies they turn with the copy. Armature bones stay with the part and follow a move, rotation, scale or mirror of the whole part.
- Marks ride along the same way: seams and sharp marks as edge layers (a child edge of a marked edge stays marked; the older position rule still adds edges lying on a marked edge), every UV map as a corner layer, the active one included (interpolated in the old face each new face comes from, copied with copied faces; a boolean tool's own UVs go to the faces taken from it; `symmetrize` reads the replaced half at its mirror image; faces with no old face to read get (0, 0), and one note per part says how many and from which ops), custom normals as world-space corner vectors (interpolated, turned with mirrored and arrayed copies, negated on faces that now face the other way, as with `shell`), face strengths as a face layer (faces from an operand without strengths are medium). A mark is reported as dropped only when no new element carries it (e.g. seams on edges a bevel removed).

```text
body = box(2, 2, 2) | attr("w", expr="0.5*z + 0.5") | subdivide(2) | displace(1, expr="w*0.2", direction="z")
lid  = box(2, 2, 0.4) | attr("crease_edge", 1, domain="edge", sel="top_rim") | subsurf(2)
hot  = body | transform(verts="attr:w>0.8", move=(0, 0, 0.1))
cap  = box(2, 2, 2) | subdivide(1) | vgroup("keep", sel="z>-0.1") | mask("keep") | thicken(0.05)
fade = body | vgroup("near") | vweight_proximity("near", target=(0, 0, 2), mode="object", min=0.5, max=2.5) | displace(0.2, vgroup="near")
tint = box(2, 2, 2) | subdivide(1) | vcolor("paint", expr="(0.5 + 0.5*x, 0.2, 0.5 - 0.5*z)")
turn = tint | vcolor_convert("paint", domain="corner") | vcolor_rotate("top") | vcolor_reverse("bottom")
face = box(2, 2, 2) | subdivide(2) | shape_key("tall", offset="(0, 0, 0.5*(z + 1))") | shape_key("wide", expr="(1.25*x, y, z)")
half = face | shape_mix("tall", 0.5, "wide", 1)
late = face | shape_mix(time=15)
soft = face | shape_key("tall", slider_max=2, interpolation="bspline") | shape_mix("tall", 1.5)
both = face | shape_key("both", mix=[("tall", 0.5), ("wide", 1)]) | shape_blend("wide", 0.5, sel="z>0") | shape_key_mirror("both") | shape_key_move("both", "top")
leg  = box(0.4, 0.4, 4) | subdivide(2) | armature(bones=[("lower", (0,0,-2), (0,0,0)), ("upper", (0,0,0), (0,0,2), "lower")])
bent = leg | pose("upper", (60, 0, 0))
```

## Multiresolution

`multires(levels)` (Blender's Multires modifier) turns a part into a stack: the part becomes the base cage (level 0) and the shown mesh is its subdivision `levels` times. As in Blender, the levels show the Catmull-Clark **limit surface** (the same positions as `subsurf(n, limit_surface=true)`, open boundaries smoothed as Blender's "Boundary Smooth: All"); measured against Blender 5.1 on a cube, an L-shaped, a pentagonal and an irregular hexagonal prism at levels 1-3 every vertex agrees within 1e-6, also when a lower level of a 3-level stack is shown. `simple=true` follows Blender's Simple subdivide: level 1 is the midpoint subdivision, each further level is the limit of the level below with the cage's edges infinitely sharp, so points slide within each flat face (matches Blender within 1e-6; a cage face whose vertex average is not inside it, such as an L-shaped cap, folds in Blender and is refused here). The top level's offset from that surface is stored per vertex in the local frame (normal and tangent) of the subdivided cage. The stack travels with the part.

| Operation | Blender | What it does |
| --- | --- | --- |
| `multires(levels=1, simple=false)` | Add Multires, Subdivide | Starts a stack and shows its top; on a part that has one, adds levels (the detail is subdivided with it). |
| `multires_level(n)` | Sculpt / Viewport level | Shows level `n` (0 = cage). Edits made to the shown level since the last multires operation are folded in first. |
| `apply_base()` | Apply Base | Moves the cage so that its subdivision follows the detailed surface; the top level is unchanged and the lower levels show the sculpt. |
| `rebuild_subdiv(levels=6)` | Rebuild Subdivisions | Recovers a stack from a subdivided mesh (`subsurf` with or without `limit_surface`, `subdivide`, or any all-quad mesh with that pattern). When the mesh is exactly a Catmull-Clark subdivision the original cage is recovered (no stored detail for a limit-surface input); otherwise, as in Blender, the cage is the coarsest level's own vertices and the rest is stored as detail. |
| `unsubdivide()` | Unsubdivide | Adds a level below the cage (the cage must itself be a subdivision); on a plain part it starts a 1-level stack whose cage is made of the part's own vertices (Blender's rule: a subdivided cube cast halfway to a sphere gives a cage 1.82 wide, volume 6.006, as in Blender). |
| `multires_apply()` | Apply | Drops the stack and keeps the shown level as an ordinary part. |

Edits: any operation that keeps the shown level's vertices (and their order) counts as an edit of that level: `displace`, `set_position`, `transform`, smoothing filters, `sculpt`. It keeps the faces (a folded one may be split); the next multires operation shows the quads again. An edit at level `k >= 1` reaches the top level by linear subdivision of the vertex moves; an edit of the cage (level 0) moves the subdivided surface and the stored detail rides along in its local frames. An operation that adds or removes vertices (`subdivide`, booleans) ends the stack: start again with `multires`, or keep the shape with `multires_apply()`.

```text
head = sphere(1) | multires(3) | displace(0.1, "marmor_noise", scale=4)
chin = head | multires_level(1) | transform("z<-0.6", move=(0, -0.1, 0)) | multires_level(3)
cage = chin | apply_base() | multires_level(0)
```

## Sculpting

`sculpt(strokes, brush=, ...)` (also `sculpt(part, strokes, ...)`) applies Blender 5.1's sculpt brushes as a scripted operation, with the formulas of Blender's own brush code and the settings of its Essentials brushes. `strokes` is a list of points `[(x,y,z), ...]` (one stroke) or a list of strokes `[[...], [...]]`. Each stroke point is snapped to the closest point of the surface as it is when the stroke starts (on Blender's triangles: a non-planar quad is split along the diagonal Blender uses); dabs are laid every `spacing * radius` along the stroke and applied in order, each one reading the surface the previous dab left. `spacing=0` places one dab on every stroke point instead, with no spacing attenuation: Blender's scripted stroke (one step per stroke item), the form to use when replaying a stroke recorded in Blender. The result must stay a valid solid (or surface): a stroke that makes the part intersect itself fails.

What follows Blender:

- Per-dab strength is Blender's `brush_strength()`: `strength^2` times a per-brush factor, and for brushes with Space Attenuation divided by the overlap of neighbouring dabs, so a straight draw stroke builds `strength^2 * radius` at any spacing (a single draw dab: `strength^2 * radius / 5` at the default 10 % spacing).
- Falloff: the brush curve preset at `distance / radius`, after the brush's hardness; clay strips uses Blender's square tip (roundness 0.15) and the `z(1 - z)` depth factor below its plane.
- Area normal and centre: the falloff-weighted average of the normals and positions under `normal_radius * radius` (front-facing vertices first), taken from the stroke-start surface for brushes that do not accumulate; mirrored dabs reuse the main dab's normal and centre mirrored.
- Brushes that need the stroke direction skip the first dab, as Blender does, so they need at least two points `spacing * radius` apart.
- Grab, thumb, elastic deform and rotate move the stroke-start surface by the whole drag (Blender restores the mesh every step for them), with the falloff measured on the stroke-start positions. A grab or thumb drag that folds the surface back on itself (two faces turned to meet at more than 135 degrees) fails with what to change: a drag along the surface longer than about `radius / 1.5` (smooth falloff) makes the middle of the brush overtake the surface ahead of it, so the error names the radius that works; on a mesh too coarse under the brush it suggests `dyntopo=`; a drag that pushes the surface through the part asks for a shorter drag.
- On a plain mesh (no `dyntopo=`, no multires level) every brush reads the vertex normals of the stroke start (Blender's corner-angle weighted normals; Blender does not refresh them during a stroke), and the smooth brush's first dab reads the stroke-start positions in all its iterations, as Blender's first step does; later dabs and the mirrored passes read the current surface.
- Auto-smooth where Blender's brush has it (clay 0.25 times `1 - pressure`, so none at pressure 1; simplify 0.1) runs Blender's smooth after each dab.
- Clay thumb follows Blender's pressure stabilizer: the mean of the last 10 dabs' pressures, cleared at the stroke start, scales its strength and (Size Pressure, on by default) its radius, so its first dab does nothing and it reaches full size at the eleventh.

| Argument | Default | Meaning |
| --- | --- | --- |
| `brush` | `"draw"` | One of the brushes below. |
| `radius` | `0.25` | Brush radius in model units (Blender's radius is in screen pixels). |
| `strength` | per brush | 0..1, Blender's Essentials default per brush (draw 0.5, clay 0.3, layer 1, smooth 0.7, grab 0.4, ...). |
| `spacing` | per brush | Dab spacing as a fraction of the radius (Blender's spacing % of the diameter / 50: draw 0.2, clay strips 0.1, clay 0.06). |
| `falloff` | per brush | `smooth`, `smoother`, `sphere`, `root`, `sharp`, `linear`, `constant`, `pow4`, `inverse_square` (Blender's curve presets; draw_sharp uses pow4, clay strips smoother). |
| `direction` | `"add"` | `"subtract"` inverts the brush (Ctrl in Blender): dig instead of build, sharpen instead of smooth, magnify instead of pinch. Draw sharp and crease dig by default, as in Blender. |
| `symmetry` | none | `"x"`, `"xy"`, `"xyz"`, ...: each dab is mirrored across the named axis planes (through the origin), every mirror pass applies. Blender's Symmetry Feather: from a stroke's second step on (second dab, or a drag of two or more points), the strength is divided by how much the mirrored dabs overlap; the first step is not feathered, as in Blender. |
| `dyntopo` | off | Detail size: before each dab, edges that pass through the brush are split while longer than the detail size and collapsed while shorter than 0.4 of it (Blender's thresholds), then flipped toward Delaunay triangles; the work stays local to the brush. Faces keep their tags and material. Grab and thumb apply the drag in steps of half the detail size and refine the stretched surface before each step, so a long pull on a coarse mesh gains vertices (Blender does not run dyntopo for grab). Not with elastic_deform, rotate, layer, displacement_eraser, displacement_smear, the layer brushes, or `sel=`. |
| `detail` | `"constant"` | How `dyntopo` is measured (Blender's Detailing): `"constant"` an edge length in model units; `"brush"` percent of the radius (Blender's Brush Detail, `dyntopo=25` = radius / 4); `"relative"` percent of the part's bounding-box diagonal (Blender's Relative Detail is in screen pixels; a script has no view, so the part's size stands in for it). |
| `automask` | none | Auto-masking, decided when each stroke starts (several joined by `+` or as a list): `"topology"` only the connected piece under the stroke start; `"face_sets"` only the face set there; `"boundary"` not the open-boundary vertices (Mesh Boundary); `"face_sets_boundary"` not the vertices where face sets meet; `"cavity"` scales by a cavity factor (`0.5 + 5 * cavity_factor * h / l`, `h` the height above the neighbours' average along the normal, `l` the mean edge length, clamped to 0..1 and blurred twice: peaks 1, flat 0.5, cavities 0); `"cavity_inverted"` the opposite. With symmetry each mirrored stroke start counts. |
| `cavity_factor` | `1` | Strength of the cavity factor. |
| `color` | `(1, 1, 1)` | Paint brush colour (display sRGB 0..1, alpha optional). |
| `layer` | active | Colour layer for paint and smear: the active colour layer (one named `active`, else the first), else a new point layer `Color` that starts white. |
| `face_set` | new | Face set id the draw_face_sets brush writes; by default each stroke draws a new set (the largest id + 1). |
| `sel` | all | Mask: unselected vertices never move (any vertex selector, e.g. `"z>0"`). |
| `vgroup`, `invert_vgroup` | none | Scale every vertex move by a stored weight layer, as on the other deformers. Blender's sculpt mask freezes where it is 1, so use `vgroup="sculpt_mask", invert_vgroup=true` with a `sculpt_mask(...)` layer. Not with `dyntopo=`. |
| `height` | `0.05` | Layer brush height (Blender's absolute layer height). |
| `angle` | `90*strength` | Rotate brush: degrees about the surface normal. |
| `plane_angle` | `60` | Multiplane scrape: angle between the two planes. |
| `deform` | per brush | Pose brush (default `"rotate"`): `"rotate"` (IK: the chain turns to follow the drag), `"twist"` (roll about each segment by `angle=` degrees, less along the chain by the falloff), `"scale"` (grow or shrink by the drag along the chain; rotates too unless `lock_rotation=true`), `"translate"` (move by the drag), `"squash_stretch"` (stretch along the chain, squash across). `direction="subtract"` swaps rotate/twist and scale/translate (Ctrl in Blender). Boundary brush (default `"bend"`): `"bend"` (turn the strip about its last ring, following the drag), `"expand"` (push it along its rings), `"inflate"` (along the normals), `"grab"` (move it with the drag), `"twist"` (turn it about the boundary's direction into the mesh), `"smooth"` (smooth each ring along itself); `direction="subtract"` snaps bend and twist angles to 18 degree steps (Ctrl in Blender). Cloth brush (default `"drag"`): `"drag"`, `"push"`, `"pinch_point"`, `"pinch_perpendicular"`, `"inflate"`, `"grab"`, `"expand"` (`direction="subtract"`: contract), `"snake_hook"`. |
| `origin` | `"topology"` | Pose brush origin: `"topology"` grows the chain from the region within the radius (each segment as long as the radius); `"face_sets"` one segment per face set, starting with the face set under the stroke; `"face_sets_fk"` turns the face set under the stroke about its border with the neighbouring set (forward kinematics). |
| `ik_segments` | `1` | Pose brush: number of chain segments (1..20; scale, translate and squash use one). |
| `smooth_iterations` | `4` | Pose brush: smoothing passes over the segment weights (0..100). |
| `offset` | `0` | Pose brush: moves the chain origin further from the stroke, in brush radii (0..2). Boundary brush: the strip reaches `radius * (1 + offset)` into the mesh (0..30). |
| `boundary_falloff` | `"constant"` | Boundary brush: how the strength changes along the boundary: `"constant"`, `"radius"` (fades out over the radius from the stroke, along the boundary), `"loop"` (repeats every radius), `"loop_invert"` (repeats, alternating direction). |
| `force_falloff` | `"radial"` | Cloth brush: forces fade with the distance to the brush centre, or (`"plane"`) to the plane through the area centre across the drag. |
| `simulation_area` | per deform | Cloth brush: `"dynamic"` (around the brush, following it; most deform types), `"local"` (around the stroke start, fixed; grab), `"global"` (the whole part). |
| `sim_limit`, `sim_falloff` | per deform, `0.75` | Cloth brush: the simulated region reaches `radius * (1 + sim_limit)` (0.1..10; 2.5, pinch_point 3.5, grab 5); its outer `sim_falloff` part (0..1) blends the simulation out. |
| `mass`, `damping` | `1`, per deform | Cloth brush: vertex mass (0.01..2) and velocity damping (0.01..1; 0.01, inflate and expand 0.4, grab 0.6). |
| `softbody` | per deform | Cloth brush: Soft Body Plasticity (0..1; drag 0.5, push 0.3, pinches 0.4, others 0): how strongly the cloth keeps its stroke-start shape. |
| `pin_boundary` | `false` | Cloth brush: pin the edge of a local or global simulation area so it blends into the rest (Pin Simulation Boundary). |
| `anchored` | `true` | Pose brush: keep the chain's root in place (Keep Anchor Point); `false` lets the whole chain follow the drag. |
| `lock_rotation` | `false` | Pose brush, scale: scale without turning toward the drag. |
| `(x, y, z, p)` points | pressure 1 | Pen pressure per stroke point (Blender's stroke-item pressure, 0..1; linear between points along a spaced stroke; points without one count as 1). Blender's mapping per brush: most brushes multiply the strength by it; clay by p^4, clay strips by p^1.5, clay thumb and paint by p^2; grab, snake hook, elastic deform, pose, boundary and cloth grab ignore it; thumb and rotate take the first point's. |
| `pressure_strength`, `pressure_size` | per brush | Strength Pressure (on for most Essentials brushes; off for grab, thumb, elastic deform, pose, boundary, smear, displacement_smear, draw_face_sets, cloth grab) and Size Pressure (on for clay_thumb: radius times the pressure; clay `max(0.2, p^3)`, clay strips `max(0.3, p^1.5)`; not for the grab tools). |
| `strength_curve`, `size_curve` | straight line | Blender's pressure curves: points `[(x, y), (x, y, "vector"), ...]` in 0..1 (handles `"auto"`, `"auto_clamped"`, `"vector"`), evaluated as Blender's CurveMapping (Bézier segments, 257-entry table, output clipped to 0..1); `strength_curve_extend=` / `size_curve_extend=` `"extrapolated"` (default) or `"horizontal"`. |
| `pressure_hardness` | `false` | Hardness times the pressure; `"invert"`: times `1 - pressure`. Not for the grab tools. |
| `pressure_offset`, `pressure_area_radius` | `false` | Plane offset times the pressure (clay, clay strips, flatten, fill, scrape); the plane brushes' area radius times the pressure (flatten, fill, scrape). |
| `inverse_smooth_pressure` | clay: `true` | Clay's auto-smooth times `1 - pressure` (Blender's Clay has it on, so a stroke at pressure 1 is not smoothed). |

| Brush | What it does |
| --- | --- |
| `draw`, `draw_sharp` | Move along the area normal (draw_sharp: pow4 falloff on the stroke-start positions, digs by default). |
| `clay`, `clay_strips`, `clay_thumb` | Build toward a plane above the area centre (clay: 0.4 radius above, auto-smooth; clay_strips: 0.15 radius above, square tip, accumulates; clay_thumb: plane tilted into the stroke). |
| `layer` | Raise to `height` above the surface as it was when the stroke began (Blender's per-vertex layer displacement); repeated dabs in one stroke do not stack. |
| `inflate`, `blob` | Move along each vertex's own normal (blob also pinches toward the centre: a rounded bead). |
| `crease` | Draw a groove and pinch toward its centre line (pinch 0.5, digs by default). |
| `smooth`, `slide_relax`, `simplify` | Blender's smooth (whole passes plus a partial one per `4 * strength`; subtract: sharpen); tangential relaxation (shape kept); simplify re-meshes under the brush (with `dyntopo=`, default detail radius / 4). |
| `flatten`, `fill`, `scrape`, `multiplane_scrape` | Toward the area plane: both sides, only from below, only from above (Blender 5.1's plane brushes with their height/depth limits), two planes meeting at `plane_angle`. |
| `pinch` | Pull vertices toward the stroke line within the surface plane and along the normal (Blender: the component across the stroke and along the normal, so faces do not collapse onto the centre); subtract: magnify. |
| `grab`, `elastic_deform`, `snake_hook`, `thumb`, `nudge` | Drag: grab moves the region under the stroke's first point by `strength` times the stroke displacement; elastic_deform uses Blender's tri-scale Kelvinlet (Poisson ratio 0.4) that reaches the whole part; snake_hook moves the region under each dab to the next one (long tentacles); thumb (whole stroke) and nudge (per dab) keep only the tangential part of the motion. |
| `rotate` | Turn the region about the area normal. |
| `pose` | Blender's Pose brush: an IK chain grown from the mesh itself (no rig) from the stroke's first point, posed by the drag (see `deform`, `origin`). Each stroke point is one step of Blender's drag: the chain is re-solved at every point from where the previous one left it (the first point with no drag), and the result is applied to the mesh as it was when the stroke began. Matches Blender 5.1 within 5e-7 on 29 measured cases. Segment weights are smoothed as Blender does for a mesh in one PBVH leaf (up to 2,500 faces); on bigger meshes Blender smooths the leaves in parallel in place, so its own result depends on thread timing. |
| `boundary` | Blender's Boundary brush: works on the open boundary nearest the stroke's first point (within the radius); the strip it moves reaches `radius*(1+offset)` into the mesh, its strength falls off with the number of edges from the boundary (`falloff`) and along the boundary (`boundary_falloff`), and `deform` says how the strip moves (bend and twist pivot about the boundary, expand and inflate push it out, grab follows the drag, smooth relaxes it). Each stroke point is one step of the drag from the first point. Matches Blender 5.1 within 1e-6 on 29 measured cases. With no open boundary within the radius of the stroke start (a closed part has none) the stroke is an error. |
| `cloth` | Blender's Cloth brush: the brushed area becomes a mass-spring cloth (springs along the edges and across each pair of edges, a soft pull back to the original shape, pinned verts) that the brush force (`deform`) drives; each stroke point after the first is one simulation step of 5 solver iterations, so a result is deterministic. `simulation_area` picks the simulated verts (local: within `sim_limit` radii of the stroke start, faded by `sim_falloff`; global: the whole part; dynamic: around each point). Defaults per deform are Blender's Essentials cloth brushes. Matches Blender 5.1 within 2e-6 on 38 measured cases. Collisions with other objects are not simulated (Blender's only collide with objects that have a Collision modifier). |
| `displacement_eraser` | On a multires part, pull the shown level back toward the plain subdivision of the cage. |
| `displacement_smear` | On a multires part, smear the displacement from the plain subdivision along the stroke: each vertex's displacement blends toward those of its neighbours behind it (Blender's Smear Multires Displacement). |
| `mask` | Paint the float point layer `sculpt_mask` (Blender: `mask += falloff * strength^2`, clamped to 0..1; subtract lowers it). The shape does not change. |
| `draw_face_sets` | Faces whose centre gets a falloff times strength above 0.05 join the stroke's face set (int face layer `face_set`; a new id per stroke unless `face_set=` is given). |
| `paint` | Blend the colour layer toward `color=` by falloff times strength per dab (point or corner colours). |
| `smear` | Blend each point colour toward the colours of its neighbours behind it along the stroke (point colours). |

The layer brushes (mask, draw_face_sets, paint, smear) leave the shape alone. Sculpt reads masks and face sets through `sel=` (for example `sel="attr:face_set=2"`), `vgroup="sculpt_mask", invert_vgroup=true` (Blender's mask freezes where it is 1) or `automask="face_sets"`.

Dynamic topology edits under the brush follow Blender's Refine Method: `refine="subdivide_collapse"` (the default) splits long edges and collapses short ones, `"subdivide"` only splits, `"collapse"` only collapses (the Simplify brush always collapses). `detail="manual"` is Blender's Manual Detail: strokes leave the topology alone, and only `detail_flood_fill` refines.

`part | detail_flood_fill(size)` (or `resolution=r`, the edge length `1 / r`; no argument: resolution 3, Blender's default) is Blender's Detail Flood Fill: dynamic topology over the whole part at once, splitting every edge longer than the size and collapsing every edge shorter than 0.4 of it, pass after pass until nothing changes. The result is triangles; faces keep their tags and material. `detail="constant"` (the default) or `"manual"`; Blender refuses the fill with Brush or Relative detailing (they follow the brush radius or the view), and so does Marmor. Blender 5.1 fills a 2-unit cube at resolution 6 with 6,144 triangles (edges 0.088 to 0.125); Marmor splits at midpoints and flips toward Delaunay, so its triangles differ but stay within the size.

```text
head = sphere(1) | sculpt([[(0.3,-0.4,0.85), (0.3,0.4,0.85)]], brush="clay_strips", radius=0.2, symmetry="x", dyntopo=0.04)
nose = head | sculpt([(0, -1, 0), (0, -1.3, 0)], brush="snake_hook", radius=0.25)
smooth = nose | sculpt([(0, -1.1, 0)], brush="smooth", radius=0.3, strength=1)
lump = box(1, 1, 1) | sculpt([(0.5, 0, 0), (1.0, 0, 0)], brush="grab", radius=0.3, dyntopo=25, detail="brush")
painted = sphere(1) | sculpt([(1, 0, 0), (0.7, 0.7, 0)], brush="paint", color=(0.8, 0.1, 0.1), radius=0.3) | sculpt([(0, 0, 1)], brush="draw_face_sets", radius=0.5)
```

## Invariant metrics (`MeshInvariants`)

| Field | Observation key | Strict requirement |
| --- | --- | --- |
| `watertight` | `WT=ok` / `WT=OPEN` | Must be `true` (`boundary_edges == 0` and every undirected edge shared by 2 half-edges). |
| `non_manifold_edges` | `NM=0` | Must be `0`. |
| `boundary_edges` | `B=0` | Must be `0`. |
| `consistent_winding` | Included in `ok` | Opposite half-edge orientation across shared edges. |
| `nan_verts` | Included in `ok` | Must be `0` (all vertex coordinates finite). |
| `degenerate_faces` | Included in `ok` | Area below `1e-12` or fewer than 3 vertices. |
| `volume`, `surface_area` | `vol=...` | Positive volume; compactness `volume / surface_area^1.5 >= 1e-9` (`MIN_COMPACTNESS`). |
| `verts`, `faces`, `genus` | `V=`, `F=`, `g=` | Reported for every named part along with `bbox`, `size`, and `tags`. |

## Unit conversion table (`crates/marmor-core/src/units.rs`)

| Symbol | Accepted aliases (case-insensitive) | Meters per unit | 3MF `model/@unit` |
| --- | --- | --- | --- |
| `um` | `micron`, `microns`, `micrometer`, `micrometers`, `micrometre`, `micrometres` | `1e-6` | `micron` |
| `mm` | `millimeter`, `millimeters`, `millimetre`, `millimetres` | `1e-3` | `millimeter` |
| `cm` | `centimeter`, `centimeters`, `centimetre`, `centimetres` | `1e-2` | `centimeter` |
| `m` (default) | `meter`, `meters`, `metre`, `metres` | `1.0` | `meter` |
| `in` | `inch`, `inches` | `0.0254` | `inch` |
| `ft` | `foot`, `feet` | `0.3048` | `foot` |

## Export and import formats

| Format | Extension | Direction | Unit handling | Axis / notes |
| --- | --- | --- | --- | --- |
| Binary glTF 2.0 | `.glb` | Import + Export | Scaled to meters (`meters_per_unit()`) | Y-up conversion, sRGB→linear PBR materials (`alphaMode: "BLEND"`, `doubleSided`, `emissiveFactor`, `KHR_materials_transmission`, `KHR_materials_ior`, `KHR_materials_emissive_strength`), `TEXCOORD_0` UVs once the part has a UV map (primitives carry Blender's Generate UVs map by default, and curve, sweep, text, revolve, extrude and loft parts carry Blender's map of the converted curve; `calc_uvs=false` leaves none; `unwrap()`, `smart_project()`, `uv_project()`, ...; faces a partial map leaves out are written at (0, 0), as in `.obj`); a part without one writes no `TEXCOORD_0`, so smooth vertices stay welded (a default box map would split them at every projection change); supports multi-node `--scene` / `scene: true`. |
| glTF 2.0 in files | `.gltf` | Export (CLI & native MCP) | As `.glb` | The same model with its images as files, so that an engine compresses them itself: `name.gltf`, `name.bin` and `Textures/<image name>.png` (or `.jpg`). See [glTF with separate files](#gltf-with-separate-files). |
| OpenUSD | `.usdz`, `.usda` | Export | Declares `metersPerUnit`; coordinates stay in model units | Z-up (`upAxis = "Z"`), real polygons, normals and UV maps per corner, `UsdPreviewSurface` materials with their images, joints, levels of detail, bones, collision; `.usdz` is one file with the images inside, `.usda` is text with the images in a folder beside it; supports `--scene` / `scene: true`. See [USD](#usd). |
| STEP AP214 | `.step`, `.stp` | Export | Declares model unit in header | Faceted B-Rep solid for CAD interoperability; a part with materials carries their display colours (AP214 `STYLED_ITEM` / `COLOUR_RGB`: on the solid when it has one material, on each face otherwise); supports multi-solid `--scene` / `scene: true`. |
| 3D Manufacturing Format | `.3mf` | Export | Declares `model/@unit` | Ready for modern 3D-printing slicers; a part with materials writes them as a `<basematerials>` group (name and display sRGB colour with alpha) and every triangle carries its face's material; supports multi-object `--scene` / `scene: true`. |
| Binary STL | `.stl` | Import + Export | Raw model units (format has no unit field) | Triangulated mesh; supports combined `--scene` / `scene: true`. |
| Wavefront OBJ | `.obj` | Import + Export | Raw model units (format has no unit field) | Polygons/triangles; `vt` UVs (written when any face has UVs; faces without are written at (0, 0), as in `.glb`), `vn` corner normals and `s` smoothing groups both ways; materials both ways through a `.mtl` library written next to the file (`mtllib`/`usemtl`; `Kd`/`Ke` linear colour, `d` alpha, `Ns` and `Pr` roughness, `Pm` metallic, `Ni`; import reads the `.mtl` files beside the `.obj`); supports multi-object `o <name>` `--scene` / `scene: true`. |
| PNG preview | `.png` | Export | Scale-invariant framed view | Pure-Rust software rasterizer (4-view `quad` default; single views on native CLI); supports `--scene` / `scene: true` to render all named parts together with materials. |
| Film | `.gif` | Export | Scale-invariant framed view | A turn of the model, or a clip playing (`--view iso@open`); 25 pictures per second, 255 colours; supports `--scene` / `scene: true`. See [films](#films). |
| UV layout | `.uv.svg`, `.uv.png`, `.uv.eps` | Export | UV unit square, 1024 px (`name.uv-WxH-oF.png` for size and fill opacity; `-udim` / `-uvtile` for one file per tile) | Blender's Export UV Layout: faces of the active UV map; `--scene` / `scene: true` overlays all parts. See [UV tools](#uv-tools). |
| Texture folder | `<engine>.textures` | Export (CLI & native MCP) | None | The images of every textured part as files, packed for the engine (see [Texture files](#texture-files)). |
| SVG blueprint | `.svg` | Export | Dimensioned in model units | 3-view orthographic engineering drawing; supports `--scene` / `scene: true` for multi-part scenes. |
| Blender file | `.blend` | Export (CLI & MCP) | Scaled to meters via glTF bridge | Invokes local Blender (`BLENDER_BIN` or `blender` on `PATH`); supports `--scene` / `scene: true`. |

### glTF with separate files

```bash
marmor eval --scene --out model/crate.gltf crate.marmor     # crate.gltf, crate.bin, Textures/crate_BaseColor.png, ...
```

Unity's glTFast keeps the images inside a `.glb` uncompressed: no *Max Size*, no compression, 21 MB for each 2048 px image. Images that are files go through the engine's own texture importer. Everything else is as in the `.glb`: nodes, levels, bones, clips, shape keys.

- Two images of one name become `name.png` and `name_2.png`, also where the names differ only in upper and lower case. Characters that Windows refuses in a file name become `_`, and a name is cut after 100 bytes. Where the system takes `kit.png` and `KIT.png` for one file, the file keeps the name it has, and the `.gltf` names it so.
- Files that the export did not make stay: your own pictures, and those of another `.gltf` in the folder. An image that would replace one gets another name (`paint_2.png`); a foreign `name.bin` stops the export. The `.gltf` lists the images it made in `asset.extras.marmor_files`, and the next export replaces only those. An image that the script reads is yours, even when an export made it once. When one of the files cannot be written, the model that was there stays whole. An export that is killed can leave files that end in `.tmp`; the next one of the same `.gltf` removes them.
- An image that `mat()` packs is called after the material: `arm_orm.png` for `mat("arm", roughness_map=...)`.
- `load()` reads both from disk. Bytes alone (npm, WASM, the HTTP server) cannot hold several files and refuse `.gltf`; use `.glb` there.

### USD

`.usdz` is one file to hand over or to open on a phone. `.usda` is text, with its images in the folder `<name>_textures` beside it; bytes alone (npm, WASM) cannot hold that folder, so a model with images needs `.usdz` there.

```bash
marmor eval --scene --out drum.usdz --out drum.usda drum.marmor
```

| In the model | In the file |
|---|---|
| Scene | `/Root`, the default prim, with `metersPerUnit` and `upAxis = "Z"`. The geometry keeps Marmor's axes and unit. |
| Part | An `Xform` with the part's pivot, holding a `Mesh` of the same name. Groups are `Xform`s above it. |
| Joint | The same nesting and pivots as in the `.glb`. Type, axis, limits and parent are `userProperties:marmor_joint_*`, which Blender shows as custom properties. |
| `inst` copies | Instanceable references to one shape under `/Root/Prototypes`. |
| Faces | As modelled, with `subdivisionScheme = "none"`. Viewers fill a polygon as a fan from its first corner, so a concave face, or one around a hole, is cut into convex pieces first. |
| UV maps | `primvars:st`, `primvars:st1`, ... per corner. |
| Colour layer | `primvars:displayColor` (linear) and `displayOpacity`. A material without a colour image reads it. |
| Materials | One `UsdPreviewSurface` each, with a `GeomSubset` per material on parts that have several. Colour images are `sRGB`, the others `raw`. Placement, tint, strength, clear coat, opacity and cut-off are kept. |
| `transmission` | Less opacity: preview materials have no transmission. |
| Levels of detail | A variant set `LOD` on the asset, with `LOD0` chosen. Switching it switches the moving parts too. |
| Collision shape | A guide mesh, hidden in renders, with the physics collision schema. |
| Bones | A `SkelRoot` with a `Skeleton` (bind and rest pose) and joint weights. |
| Shape keys | `BlendShape` prims with their offsets under the mesh. USD moves them by way of a skeleton, so a part without bones gets one of a single, still bone. |
| [Sockets](#sockets) | An empty `Xform` with `userProperties:marmor_socket`, under its part or beside the skeleton. |
| [Clips](#animation-clips) | A variant set `Clip` on `/Root`: time samples on the joints, a `SkelAnimation` for bones and shape keys. |

A bone or part whose name has characters that USD does not allow (`arm.L`) is written as `arm_L`; the full name is kept as the display name. A colour layer under a colour image is not written.

Import (`load("path.glb|gltf|obj|stl", yup=, weld=, parts=, clips=)`): of a game asset with levels only the full level is read, without its lower levels and collision shapes; `parts=["crate_LOD1"]` or `parts=["head_*"]` chooses parts of a `.glb` by name. The vertices keep the file's order (an OBJ's `v` lines that faces use, in turn; a GLB's POSITION accessors, primitive by primitive), so a part read twice from files of one topology lines up vertex for vertex (`shape_key(from=)`), and an OBJ written by Marmor reads back with the same indices. Points closer than 1e-5 are welded into one vertex by default (the first of them in the file); `weld=false` keeps every point of an OBJ or GLB (an OBJ whose seams repeat points then stays open there), and a number is the weld distance (scene units). An STL stores each triangle's corners apart and is always welded.

The skeleton of a `.glb` comes in with the part: bones, their order and their weights, so `pose()` and `animate()` find them by name. Bones of other programs have axes of their own; here every bone stands in the axes of the model, as after `armature()`, and looks and moves the same. Where such a file does not say how long a bone is, it reaches to the bones that hang on it. `clips=true` also reads the movements of the bones, with keys at most 10 degrees apart; `load()` then takes no `rot`, `at` or `z0`. Movements of shape keys and of nodes that are no bones stay out, and so does a skeleton of more than 240 bones, with a note.

A loaded part looks as it does in its file. Where the normals of a `.glb` are Marmor's own shading (flat, `smooth()` or the usual 30 degrees, to within 1 degree), the part takes that setting and later edits shade as usual. Other normals of a `.glb`, and `vn` on every corner of an `.obj`, become custom normals, as in Blender; `flat() | smooth()` drops them and shades anew. A `.glb` may be 256 MB (its JSON 32 MB, an `.obj` or `.stl` 32 MB). The images of a scene are decoded up to 128 megapixels, eight of 4096 px (32 on the server and in WASM), of each file the colours of all materials first; a warning names those that are kept in the file but not shown or baked. An image that the scene has already, as when one file is read twice, counts once. However many models a scene holds, each `load()` may decode 32 megapixels of new images, and the images of loaded models take nothing from the limit of `mat(color_map=)`. A file whose shells lie in each other is refused as one part, except one that Marmor wrote (several parts of a scene, or a group of `game_ready`): it comes back in to be painted, moved and exported; a boolean on it still needs clean shells. In a file that Marmor wrote only points of the same part are welded, so parts that lie flush stay two bodies.
