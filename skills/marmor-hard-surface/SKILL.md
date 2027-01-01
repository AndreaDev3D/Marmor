---
name: marmor-hard-surface
description: Machined, cast, moulded and sheet-metal parts that look made in a factory and shade cleanly in games and film - bevel width for the viewing distance, real bevel or normal map or hard edge, weighted normals, panel lines, recesses, vents, screws, hinges, seams, wall thickness and draft, creases for subdivision, mid-poly or high-to-low, cuts that shade badly, and detail in three sizes. Use when the user asks for hard surface modelling, a machine, housing, casing, cabinet, sci-fi panel, greebles, panel lines, bevels or screws, a mid-poly or high-poly model, or says edges look too sharp or computer-made, shading has dark smudges, or detail looks noisy.
---

# Hard Surface in Marmor

`marmor-modeling` says which shape to use and how to keep booleans alive. This skill is about edges, joints and detail that hold up from the distance people see them.

## 1. Decide First

**The nearest viewing distance** sets the bevel width and the smallest detail worth modelling. **How the real part is made** sets the kind of edge (section 4). Then the workflow:

| Workflow | What it is | Take it for |
|---|---|---|
| Mid-poly | One mesh with real bevels; tiling materials and decals, no bake from a high model | Large things and many parts: ships, machines, architecture |
| High to low | A detailed model baked onto a simple one | Small and medium props with a texture of their own, mobile, web |
| Subdivision | A quad cage, smoothed when it is rendered | Film, product pictures, the high model of a bake |

For Nanite see `marmor-performance`.

## 2. Bevels: How Wide, How Many

No real edge is sharp, and a sharp edge gives light nothing to reflect from. But a bevel shows only when it covers pixels: at 1080p and 60 degrees from top to bottom, one metre is `935 / distance` pixels. In test renders half a pixel was invisible, one hardly showed, two drew a clean line, four read as a shape.

**Bevel for 2 pixels = 2.1 mm per metre of distance** (half of that for 4K). So 0.9 mm on a tool in the hand (0.4 m), 6 mm on a prop at 3 m, 21 mm at 10 m, 64 mm at 30 m. A game bevel is nearly always **wider than the real one**: it stands for the highlight, not for the measure.

**Three widths per model:** body, medium parts, fittings. One width on everything looks like soap, a random one careless.

**`boundary(top)` takes every face that looks up,** the floor of a pocket and the step of a socket too. Say how high the rim is: `bevel("boundary(top) and z>3", 0.08, 1)`.

What an edge costs, measured on a box (vertices as the graphics card counts them):

| Edge | Triangles | Vertices | Use |
|---|---|---|---|
| Hard | 12 | 24 | Under 1 pixel, hidden, far levels |
| `bevel(all, w, 1)` | 44 | 33 | The normal game edge. With the right normals it looks round |
| `bevel(all, w, 2)` | 108 | 72 | Close to the camera, on the outline |
| `bevel(all, w, 3)` | 188 | 115 | Large radii |

A hard edge is not free either: every corner is stored once per side.

**Thin diagonal lines on a flat face** are folded triangles, not paint. In one set of shelves and boxes they came from `bevel(vertical, ...) | bevel(sharp, ...)`; `bevel(top, ...) | bevel(bottom, ...)` on the same blocks had none.

**Never name a part `top`, `front` or like another face.** `faces=top` then gets a shape, and the error says "expected string".

## 3. Normals: Flat Faces Must Stay Flat

Dark smudges on flat faces come from corner normals that lean over the bevel. They must follow the **large** face.

| Shading of the bevelled box | Flat faces off by |
|---|---|
| Marmor's `bevel` (it sets the normals, `harden_normals`) | 0 degrees |
| Smooth, one segment, normals not hardened | 29 degrees |
| Imported, two segments, smooth | 15 degrees |
| The same after `weighted_normal()` | 1.3 degrees |

- **Marmor's bevels need nothing.** For an imported mesh add `weighted_normal()`.
- **Every hard edge needs a UV border,** or a baked normal map shows a line there. A UV border may stay smooth. Where both meet the vertex is split only once. `bake()` and `game_ready()` do this for you; for your own UVs see `marmor-uv`.
- **Let the engine import the normals.** "Recalculate" in the importer throws all of this away.

**Cuts into curved surfaces shade badly:** the new corners lie on straight facets. A hole in the side of a cylinder put the normals off by up to 7 degrees at 24 segments, 3.4 at 48, 1.8 at 96. So take 48 or more on a shiny round body with holes. Better, put the hole in a **flat pad**, as real castings do, or cover its edge with a flange or bezel (section 6). Bevel after the cut: a cut through a bevel ends its band in slivers.

**A shiny shell (car, drone, helmet): let the thinned mesh carry the normals of the fine one, and cut afterwards.** `cut` keeps the normals it finds and gives the new walls their own. In the other order the pocket's walls inherit the hull's normals and turn black. A hull of 10,000 triangles then reflects like one of 20,000.

**The stripe test** shows dents and bent shading that no grey picture shows: chrome on the shell, a row of thin lamps above it, a photograph. The stripes must run on evenly, also right beside an opening.

```marmor
units("cm")
_fine = box(24, 40, 12) | subsurf(4) | smooth()
shell = _fine | decimate(0.4) | smooth(35) | data_transfer(_fine, data=["normals"], loop_mapping="polyinterp_nearest") | cut(box(9, 14, 20, at=(0, 4, 8)))
  | mat("test", color="#C9CCCF", metallic=1, roughness=0.03)
_lamp = box(90, 1.2, 0.4) | mat("lamp", color="#FFFFFF", emissive="#FFFFFF", emissive_strength=4)
lamps = inst(_lamp, at=[(0, -45 + 6*i, 45) for i in range(16)])
```

`marmor render shell.marmor --scene --mode photo --eye 0,-60,34 --look 0,0,0 --fov 26 --size 1200x800 --out stripes.png`

**Smooth and faceted pieces in one part:** each keeps its look when you join or cut them. Give every piece its shading first (`flat()`, `smooth()`, a bevel), then `add` it. A cut leaves crisp rims.

## 4. Edges Tell How It Was Made

| Process | Edges and walls | Numbers |
|---|---|---|
| Milled, turned | Flat faces, crisp 45 degree chamfers; pocket corners have the cutter's radius | Put the chamfer into the `revolve` profile |
| Cast | Soft everywhere; flat raised pads where something is bolted on | Inside radius no larger than the outside corner it runs round, or `fillet` leaves the edge sharp |
| Moulded plastic | Even walls that lean, ribs inside, a parting line | ABS wall 1.1 to 3.6 mm, ribs 40 to 60 % of it; draft 0.5 degrees at least, 2 usually, 3 to 5 with texture |
| Folded sheet | One thickness, round bends, flanges | Sheet 0.6 to 6.4 mm, inside bend 0.8 to 3 mm, flange at least 4 x thickness, holes 1 x thickness wide or more and 4 x away from a bend |

**A casting with machined faces.** The bolts sit on pads, not on the rough skin.

```marmor
units("mm")
def across(p) = p | rot(90, 0, 0) | move(0, 0, 50)      # a turned part, laid along the shaft
def slot(l, w, h) = cyl(w / 2, h, segs=24, at=[(-l / 2, 0, 0), (l / 2, 0, 0)]) | add(box(l, w, h))
# cast faces: soft, R 4 outside and R 3 inside
_foot = box(148, 48, 14, z0=0) | bevel(vertical, 12, 5) | bevel(top_rim, 2, 2)
_dome = across(cyl(34, 28, segs=48)) | add(box(68, 28, 46, at=(0, 0, 27))) | bevel("sharp and z>10", 4, 3)
# machined faces: flat, raised above the casting, with a crisp 1 mm chamfer
_pad = slot(10, 22, 4) | bevel(top_rim, 1, 1)
_boss = across(cyl(28, 36, segs=48) | bevel(all, 1, 1))
_bore = across(revolve([(0, -20), (27, -20), (24, -17), (24, 17), (27, 20), (0, 20)], segs=48))
housing = _foot | add(_dome) | fillet(3, "concave", segs=3) | add(_boss) | add(_pad, at=[(-55, 0, 14), (55, 0, 14)])
  | cut(_bore) | cut(slot(6, 11, 60), at=[(-55, 0, 0), (55, 0, 0)])
   | mat("cast_iron", color="#3F5E73", roughness=0.6)
# bought parts: the chamfers are already in the turned profile
bearing = across(revolve([(12.5, -15), (15.5, -15), (16, -14.5), (16, -12), (20, -12), (20, -14.5), (20.5, -15), (23, -15), (23.95, -14), (23.95, 14), (23, 15), (20.5, 15), (20, 14.5), (20, 12), (16, 12), (16, 14.5), (15.5, 15), (12.5, 15), (12.5, -15)], segs=48))
  | mat("steel", color="#B9BEC2", metallic=0.9, roughness=0.3)
_bolt = cyl(9.24, 6.4, segs=6, z0=17.9) | bevel(top_rim, 0.8, 1) | add(cyl(5, 17, segs=16, z0=1)) | add(cyl(10, 2, segs=24, z0=16) | bevel("top_rim", 0.3, 1))
bolts = _bolt | array(2, (110, 0, 0), union=false) | move(-55, 0, 0) | mat("zinc", color="#C9C6B8", metallic=0.9, roughness=0.35)
```

**A moulded housing.** The parting line at z = 15 is the widest place, so both halves leave their mould. A tongue guides them, posts take the screws, the rib is 0.55 of the wall.

```marmor
units("mm")
wall = 2.2
def draft(h) = 1 - 2 * h * tan(rad(1.5)) / 64           # 1.5 degrees, as a scale of the far end
def low(d, z0, z1=15) = box(64 - 2*d, 112 - 2*d, z1 - z0, z0=z0) | bevel(vertical, 12 - d, 6) | transform("bottom", scale=(draft(z1 - z0), draft(z1 - z0), 1))
def up(d, z0, z1) = box(64 - 2*d, 112 - 2*d, z1 - z0, z0=z0) | bevel(vertical, 12 - d, 6) | transform("top", scale=(draft(z1 - z0), draft(z1 - z0), 1))
def four(p) = p | array(2, (44, 0, 0), union=false) | array(2, (0, 92, 0), union=false) | move(-22, -46, 0)
_low = low(0, 0) | bevel("boundary(bottom)", 2.5, 3) | bevel("boundary(top)", 0.35, 1)          # the two 0.35 chamfers
_up = up(0, 15, 27) | bevel("boundary(top)", 2.5, 3) | bevel("boundary(bottom)", 0.35, 1)       # make the seam visible
_tongue = low(1.25, 12, 16.5) | cut(low(wall, 10, 20))
base = _low | cut(low(wall, wall, 20)) | add(_tongue) | add(four(cyl(3.2, 13, segs=20, z0=1.5))) | add(box(1.2, 60, 6, z0=1.5))
  | cut(four(cyl(3, 5, segs=20) | add(cyl(1.7, 40, segs=16)))) | mat("abs_dark", color="#3B4046", roughness=0.6)
_keys = [(15*i - 45*floor(i/3) - 15, 16*floor(i/3) - 34, 0) for i in range(6)]
cover = _up | cut(up(wall, 10, 27 - wall)) | cut(low(1.1, 10, 16.7)) | cut(cyl(5.3, 20, segs=24, z0=20), at=_keys)
  | add(four(cyl(3.2, 11, segs=20, z0=14.6) | cut(cyl(1.3, 22, segs=16, z0=2)))) | mat("abs", color="#D8D4C8", roughness=0.55)
keypad = box(46, 31, 1.5, z0=22.9) | move(0, -25.5, 0) | add(cyl(5, 6, segs=24, z0=22.9) | bevel(top_rim, 0.8, 2), at=_keys) | mat("rubber", color="#C8552B", roughness=0.8)
clearance(keypad, cover)
```

## 5. How Parts Hold Together

| Joint | Model | Sizes in mm |
|---|---|---|
| Socket screw | Chamfered head, hex socket, in a slightly wider counterbore | Head M3 5.5, M4 7, M5 8.5, M6 10, M8 13, M10 16; as high as the thread is thick; socket 2.5, 3, 4, 5, 6, 8 |
| Hex bolt | Chamfered top, a washer | Across the flats M4 7, M5 8, M6 10, M8 13, M10 16 or 17 |
| Bolt hole | A little wider than the bolt | M3 3.4, M4 4.5, M5 5.5, M6 6.6, M8 9 |
| Moving panel | An even gap all round | 3.5 to 4.5 on good car bodies; others in `marmor-modeling`, section 5 |

- **Screws come in patterns:** in the corners, then evenly along the edge they hold. One in the middle holds nothing.
- **Leave out what nobody sees:** threads, nuts, the end of a shaft. The two bolts above cost 240 triangles each; for a wall of them use a decal or a bake.

A folded cabinet with a door that really opens: neck, gasket, hinge, lock with a cam.

```marmor
units("mm")
s = 1.5                                                 # sheet thickness. Every bend: 1.5 inside, 3 outside
px = 155.2                                              # hinge pin: outside the skin, in the gap between door and body
py = -61
_pin = [(px, py, -130), (px, py, 130)]
_bore = cyl(2.6, 60, segs=12)
def knuckle(z) = cyl(4.5, 14, segs=20, at=(0, 0, z))
def leaf(y, l, z) = box(s, l, 14, at=(150.5 - px, y - py, z))
def lid(w, h, y0, y1, r) = box(w, y1 - y0, h, at=(0, (y0 + y1)/2, 0)) | bevel("sharp and not boundary(back)", r, 2)
def side(p) = p | rot(90, 0, 0) | rot(0, 0, 90)         # an (y, z) outline, extruded along x
# body: a neck that the door closes over, a return lip round the opening
_out = box(300, 120, 400) | bevel(all, 3, 2) | add(box(284, 20, 384, at=(0, -64, 0)) | bevel(vertical, 3, 2))
_in = box(297, 117, 397) | bevel(all, 1.5, 2) | add(box(281, 30, 381, at=(0, -57.5, 0)) | bevel(vertical, 1.5, 2))
body = _out | cut(_in) | cut(box(262, 60, 362, at=(0, -90, 0)))
  | add(knuckle(-14.5) | add(knuckle(14.5)) | add(leaf(-45, 32, -14.5)) | add(leaf(-45, 32, 14.5)) | cut(_bore), at=_pin)
  | mat("grey", color="#9AA3A3", roughness=0.55)
# door: a pan with pressed louvres
_hood = side(extrude2d([(0.7, 0), (-8, 0), (-8, 2), (0.7, 14)], -45, 45)) | bevel("boundary(front)", 1.5, 2)
_slot = side(extrude2d([(3, -1), (-6.5, -1), (-6.5, 1.5), (0, 10), (3, 10)], -43.5, 43.5))
_rows = [(0, -80, -150 + 20*i) for i in range(5)]
door = lid(300, 400, -80, -62, 3) | cut(lid(297, 397, -78.5, -60, 1.5)) | add(_hood, at=_rows) | cut(_slot, at=_rows)
  | cut(cyl(8.2, 9, segs=24, axis=y, at=(-118, -80, 0))) | add(knuckle(0) | add(leaf(-70, 18, 0)) | cut(_bore), at=_pin)
  | mat("grey", color="#9AA3A3", roughness=0.55) | joint("body", "revolute", axis="z", limits=(0, 120), pivot=(px, py, 0))
pins = cyl(2.3, 46, segs=12) | array(2, (0, 0, 260), union=false) | move(px, py, -130)
  | mat("zinc", color="#C9C6B8", metallic=0.9, roughness=0.35) | joint("body", "fixed")
gasket = box(283, 4, 383, at=(0, -76.5, 0)) | cut(box(264, 10, 364, at=(0, -76, 0))) | mat("rubber", color="#1C1D1E", roughness=0.9) | joint("door", "fixed")
# lock: its cam closes behind the return lip
latch = cyl(12, 3, segs=32, axis=y, at=(-118, -81.45, 0)) | bevel("boundary(front)", 1, 2) | add(cyl(8, 14, segs=24, axis=y, at=(-118, -74, 0)))
  | add(box(26, 3, 12, at=(-125, -69, 0))) | cut(box(2.5, 5, 13, at=(-118, -83, 0)))
  | mat("zinc", color="#C9C6B8", metallic=0.9, roughness=0.35) | joint("door", "revolute", axis="y", limits=(0, 90), pivot=(-118, -76, 0))
def turned(p, a) = p | move(-px, -py, 0) | rot(0, 0, a) | move(px, py, 0)
_open5 = turned(door, 5)
_open120 = turned(door, 120)
clearance(_open5, body)
clearance(_open120, body)
clearance(latch, body)
```

All three answers are `CLEAR`. The 5 degree test matters most: hinges fail just after they start to open. `THIN_WALL` in the lint is normal for sheet metal.

## 6. Panel Lines, Recesses, Vents

- **Wide enough to see.** A real 4 mm car gap disappears beyond 2 m. Draw it 6 to 8 mm wide on a model seen from 3 m, or put it in the texture.
- **Long press lines are geometry.** A painted line less than 2 texels wide breaks into dashes that read as stitching. A cut 3.2 mm wide and 2.4 mm deep with steep walls costs 12 to 20 triangles on a panel and stays crisp in every level; V grooves at 45 degrees vanish, because weighted normals smooth them away. `mat("gap", color=..., faces="tag:bool:cut")` darkens the inside of all cuts at once.
- **On a curved skin the same:** make the seam a thin closed outline (1.5 mm wide), lay it on the skin, give it 1.2 mm of depth and cut with it: `cut(slot | mat("gap", color="#1C1B1A"), material_mode="transfer")`. All seams of a drone, 84 cm of them, cost 2,100 triangles. Painted seams of 2 texels looked like cord wherever they ran diagonally over the texture.
- **Grooves cost.** Two rings and a hatch take the hull below from 324 to 2,288 triangles. For many lines use decals or a trim sheet (`marmor-environments`).
- **Let a line run past the edge** by a few millimetres. It then leaves the part straight and open, also over a rim that is already rounded.
- **Lines follow the structure:** over frames, right round the body, meeting at right angles. Sheets do not end in the middle.
- **A vent has depth:** frame, slanted blades, a dark box behind.

**A seam that ends inside a face** is an open path: `groove([[(-9, -3), (9, -3)]], width=0.6, depth=0.3, closed=false)`, points as (right, up) pairs.

**Lines and plates on a domed shell** (helmet, tank, fuselage) go wrong when they are cut into a finished sphere: crossing cuts fail or leave slivers, and a bevel beside a sliver shrinks to nothing. Compute the shell instead, as a `polyhedron` from a grid whose rows already run along the lines:

- Six rows for each panel line: surface, edge, floor, floor, edge, surface. The line is then part of the mesh and bends with it.
- A plate on the shell is a strip of the same grid, lifted, with its own two rows for the bevel. No boolean.
- Inside and outside of a hollow shell use the same grid, so an opening is a row of quads between them. `WT=ok` does not tell you that a hole broke through; `g=` does: 0 for a cap, 1 for a tube.
- `polyhedron` wants its faces turned outwards. If `vol=` is negative, reverse every face.
- Where a round part meets a shell at a shallow angle, give it a step of 1.5 to 4.5 mm. Without one the seam wanders and the two surfaces flicker through each other.
- `join()` refuses shells that overlap. Union them with `add`, or leave a gap. It also refuses shells that share a wall, as two halves of a beam that meet in the middle. In a script that writes parts by loop, use `add` everywhere: it takes pieces that touch, overlap or stand apart.

```marmor
units("m")
r = 0.9
def on_hull(p, x, y) = p | move(0, 0, r) | rot(-asin(y / r) * 180 / pi, 0, 0) | move(x, 0, 0)      # stand a part on the skin above (x, y)
def frame(x) = [(x, -0.95), (x, 0.95)]
def plate(x0, y0, x1, y1, c) = [(x0+c, y0), (x1-c, y0), (x1, y0+c), (x1, y1-c), (x1-c, y1), (x0+c, y1), (x0, y1-c), (x0, y0+c)]
def six(p) = p | on_hull(-0.5, -0.36) | join(p | on_hull(-0.5, -0.04), p | on_hull(0, -0.36), p | on_hull(0, -0.04), p | on_hull(-0.25, -0.385), p | on_hull(-0.25, -0.015))
_skin = cyl(r, 2.4, segs=96, axis=x) | cut(cyl(r - 0.05, 3, segs=96, axis=x)) | cut(box(4, 4, 2, at=(0, 0, -0.75)))
hull = _skin | groove([frame(-0.7), frame(0.6)], 0.008, 0.006, profile="square")
  | groove(plate(-0.55, -0.42, 0.05, 0.02, 0.05), 0.008, 0.01, profile="square", closed=true, tag="hatch")
  | cut(six(cyl(0.010, 0.02, segs=16))) | cut(box(0.404, 0.264, 0.4) | on_hull(0.32, -0.3))
  | mat("paint", color="#6E7C78", roughness=0.5) | mat("gap", color="#23282A", roughness=0.8, faces="groove_floor or groove_wall")
_screw = cyl(0.0085, 0.02, segs=16, z0=-0.0215) | bevel(top_rim, 0.0012, 1) | cut(box(0.012, 0.002, 0.004, at=(0, 0, -0.0015)))
screws = six(_screw) | mat("steel", color="#AEB2B0", metallic=0.9, roughness=0.35)
_fin = box(0.39, 0.004, 0.05) | rot(50, 0, 0) | array(6, (0, 0.04, 0), union=false) | move(0, -0.1, -0.022)
vent = box(0.44, 0.3, 0.03, z0=-0.018) | bevel(vertical, 0.02, 3) | bevel(top_rim, 0.004, 2) | add(box(0.4, 0.26, 0.14, z0=-0.15)) | cut(box(0.38, 0.24, 1, z0=-0.14)) | add(_fin)
  | on_hull(0.32, -0.3) | mat("dark", color="#30373A", roughness=0.6)
```

**Folded sheet panels** (fairings, covers, armour of a machine). Tried on a hover quad of 2.3 m:

- Name the corners in pixels of the drawing, list the faces, and let a small script print one `polyhedron`: the outer corners, and inner corners solved from the planes of the faces, so the sheet is equally thick everywhere. One tag per face.
- **Move the fourth corner into the plane of the other three** before building. 2 mm off already shows as a diagonal crease.
- Then `bevel("(tag:f0 and tag:f1) or (tag:skin and tag:rim)", 0.5, 2)` rounds only the folds and the outer rim. Sheet 9.5 mm, radius 5 mm and gaps of 3.4 mm look like pressed steel; sheet 5 mm with radius 2 mm looks like folded card.
- **A dark strip behind every gap,** 15 mm to each side and 0.3 mm into the sheets. Without it daylight shines through some gaps from some directions.
- After a hole in a large bevelled face, end the part with `weighted_normal()`, or its shading smears over the whole face.

**Covers, frames and doors on a curved skin** are better laid on than cut out: draw the outline flat, chamfer it there, cast every point onto the skin and lift it along the normal. The chamfer must be smaller than the smallest corner radius. **A door in a curved skin is one flat plane:** fit it to the skin in the doorway and blend the skin into it round the edge. The wall of the frame runs along the direction in which the door opens, or the door pinches in the first degrees.

**Look at a cut before you believe a gap.** `intersect(box(20, 0.4, 30))` through door, frame and seal, each in its own colour, showed in one picture a door 1 mm larger than its hole and a seal that closed the whole doorway. From outside both looked perfect.

**A tone line across a side that should be flat** is a shallow fold, here of 7 degrees, with each half shaded flat. A small bevel only draws a second line. Give the skin soft normals before the pockets are cut (section 3), so that they run over the whole height of both faces.

**Two chamfered housings that plug into each other leave a triangular hole at the corner.** End the chamfer before the joint and let a shoulder carry the outline of the outer one through.

**A scoop that runs out into the hull** is one cut whose floor rises into the skin at the open end. A sunk plate with a frame needs a gap and a seam that nobody can explain.

**A black hole beside a panel is a missing part,** not a shading fault. A folded cover with two screws and a grommet for the hose costs 700 triangles.

## 7. High to Low

Both models side by side: 6,130 triangles on the left, 116 on the right. Finish with `del("detailed")`.

```marmor
units("mm")
def slab(n) = box(90, 60, 14, z0=0) | bevel(vertical, 10, 4) | bevel("boundary(top)", 2, n)
_at = [(-35, -20, 0), (35, -20, 0), (-35, 20, 0), (35, 20, 0)]
_bore = cone(4.8, 6.4, 4, z0=11.5)
_dish = cone(14, 17.5, 4, z0=11)
_rib = extrude2d([(-1.6, 0), (1.6, 0), (0.7, 2.2), (-0.7, 2.2)], -17, 17) | rot(90, 0, 0) | move(0, 0, 10.8)
_head = cyl(4.25, 5, segs=24, z0=9) | bevel(top_rim, 0.7, 2) | cut(cone(2.0, 2.9, 4, segs=6, z0=11.6))
detailed = slab(3) | cut(_dish) | cut(_bore, at=_at) | add(_rib | intersect(cyl(15.5, 30, segs=48)), at=[(-6, 0, 0), (0, 0, 0), (6, 0, 0)]) | add(_head, at=_at)
  | bevel("sharp and z>11.2", 0.35, 2) | mat("paint", color="#5E6E5A", roughness=0.5)
cover = slab(1) | smooth() | mat("paint", color="#5E6E5A", roughness=0.5) | bake(from=detailed, resolution=512, uv="unwrap") | move(105, 0, 0)
```

- **Slope every wall.** A bake records directions, not depth. A vertical wall covers no pixel, and the pocket looks painted on.
- **Nothing finer than a pixel.** The bake line says `3.6 px per unit`, so a 0.35 mm edge just works here.
- **Recesses, flush screws and engraving survive.** What sticks out or shows in the outline must be geometry.
- **The low mesh keeps a one-segment bevel and is `smooth()`,** or the shading runs over whole faces.

## 8. Subdivision Edges

Lay the cage out in near-square cells (`marmor-topology`, section 4), then set edges with `crease("sharp", c) | subsurf(2)`. The radius depends on the cell beside the edge. Measured with 20 mm cells:

| `c` | none | 0.2 | 0.3 | 0.4 | 0.5 | 0.6 to 0.8 | 1 |
|---|---|---|---|---|---|---|---|
| Radius, mm | 11 | 9 | 6 | 4 | 2 | 1.4 | 0 |
| Share of the cell | 57 % | 45 % | 31 % | 20 % | 11 % | 7 % | 0 |

- **Creases are cheaper than extra loops,** says OpenSubdiv's guide, but only a program that reads them keeps them. Loops survive every export.
- **Creases run as closed chains.** One that ends in the open leaves a dark dimple.
- **A cage does not lie on the drawing, its smooth surface does.** With measured points as cage points a hull missed the drawing by 3 mm on average and 12 at worst. Solve the cage in your script (least squares on the Catmull-Clark weights) so that the smooth surface goes through the points: 0.02 mm.
- **A tight loop on a round body flattens the surface beside it** and shows as a band in the reflection. Use a crease there.

## 9. Three Sizes of Detail, and Empty Space

**Large** shapes make the outline: the model must be recognisable in black. **Medium** ones say what the thing does: motor, tank, pipe. **Small** ones give scale: screws, labels, vents. Build them in this order.

- **Leave most of the surface empty.** The eye needs calm to rest and to compare. If you squint and see grey noise, take small detail away.
- **Small detail sits in groups,** where parts meet, open or are held. Never spread it evenly.
- **No greeble without a job.** Name it: pump, filter, junction box. A pipe starts and ends somewhere and has clips and flanges.

```marmor
units("m")
def wall(p) = p | rot(90, 0, 0) | move(0, 0, 0.8)       # drawn lying down, z towards the viewer; stood up at the end
def block(cx, cy, w, h, z0, d, b) = box(w, h, d, at=(cx, cy, z0 + d/2)) | bevel(vertical, b*3, 3) | bevel(top_rim, b, 2)
def flange() = cyl(0.075, 0.022, segs=32) | bevel(all, 0.003, 1) | add(cyl(0.01, 0.012, segs=6), at=[(0.058*cos(pi*i/3), 0.058*sin(pi*i/3), 0.013) for i in range(6)])
# LARGE: one calm plate, one raised body, one deep bay
panel = box(2.4, 1.6, 0.16, z0=-0.08) | groove([[(-0.05, -0.9), (-0.05, 0.9)], [(-0.1, -0.2), (1.3, -0.2)]], 0.012, 0.012, profile="square")
  | cut(block(0.62, 0.3, 0.92, 0.66, -0.04, 0.2, 0.012)) | bevel("sharp and z>-0.035", 0.004, 1) | wall() | mat("paint", color="#C4C2B8", roughness=0.55)
housing = block(-0.62, 0, 0.8, 1.3, 0.079, 0.2, 0.02) | cut(box(0.4, 0.012, 0.1), at=[(-0.62, -0.3 - 0.035*i, 0.28) for i in range(6)])
  | wall() | mat("paint_dark", color="#59666B", roughness=0.5)
# MEDIUM: a pump in the bay, fed from the housing, delivering down and back through the plate
pump = cyl(0.13, 0.46, segs=40, axis=x) | bevel("sharp", 0.02, 3) | add(cyl(0.075, 0.6, segs=32, axis=x)) | move(0.62, 0.3, 0.17)
  | add(box(0.07, 0.3, 0.23) | bevel(vertical, 0.02, 3), at=[(0.5, 0.3, 0.074), (0.74, 0.3, 0.074)]) | wall() | mat("machine", color="#3C6470", roughness=0.45)
_down = fillet_path([(0.9, 0.3, 0.17), (1.1, 0.3, 0.17), (1.1, -0.42, 0.17), (1.1, -0.42, 0.07)], 0.09)
pipes = tube([(-0.24, 0.3, 0.17), (0.34, 0.3, 0.17)], r=0.04, segs=20) | join(tube(_down, r=0.04, segs=20)) | wall() | mat("steel", color="#A9AFB0", metallic=0.9, roughness=0.35)
# SMALL: only where something is held or opened
_clip = box(0.11, 0.05, 0.165, at=(0, 0, 0.1525)) | bevel("sharp", 0.006, 1)
fittings = flange() | rot(0, 90, 0) | move(-0.21, 0.3, 0.17) | join(flange() | move(1.1, -0.42, 0.09), _clip | move(1.1, 0, 0), _clip | rot(0, 0, 90) | move(0.12, 0.3, 0))
  | wall() | mat("dark", color="#2F3639", roughness=0.5)
```

## 10. Machines From a Drawing

A hall full of machines (lift, compressor, console, crane), each small on one sheet. What made them look like real engineering:

1. **Ask what the machine does before you draw a box.** Where does the force go, what turns, where does the air, oil or current come in, how does somebody mend it? A compressor is a tank on saddles, a motor, a guarded belt, a pump with cooling ribs and one pipe back to the tank. Each answer is a part, and none of them is decoration.
2. **Measure the old model first when you replace one:** box, pivot, travel of each moving part. Build on those numbers and the new one fits at the first try.
3. **Outlines instead of boxes.** Post, bracket, cabinet side: one real profile through `extrude2d` in the direction it was rolled, bent or cut. Turned parts through `revolve`. Boxes with bevels only for covers.
4. **What sells the size:** foot plates with anchor bolts, gussets at the foot of each post, lifting eyes, hinges and a lock on every door, louvres, a cable that goes into the floor in clips. Bolts sit where two parts meet, in the corners.
5. **A dark gap below** (a plinth 3 to 5 cm further in) puts a cabinet on the floor.
6. **Colour by job, after the drawing.** One main colour a machine, dark trim for feet and vents, one signal colour for all that moves or is gripped, red only for stop. Give neighbours different main colours, or the hall looks like one block. No drawing of the colours: ask before the bake, a repaint costs a bake for each machine.
7. **Hazard stripes as thin plates of their own** (parallelograms 1 to 2 mm proud) keep a sharp edge at any texture size. Painted ones on a 15 m beam are soft.
8. **Screens:** dark glass, and on it thin glowing bars, columns and blocks as geometry or paint in `focus`. No readable text needed.
9. **Labels need a margin:** the word at most 80 % of the plate, or its first and last letter are cut off.
10. **Check the texture line of the bake.** `texture 381 px per m, covering 60 %` is healthy; a few pixels per metre or a covering below 10 % is a fault in one part, not a reason for a bigger picture.
11. **A wall full of things is a list of things.** Pipes, boxes, lamps and vents that came as one mesh are worth more as separate models, each with its pivot on the wall or on the ground: the same twenty pieces then dress every other building.
12. **Small pieces: one script with variants** (`gen.py paint monitor`), so that colours, bolts and helpers are written once. Give each variant its own texture scale; the grain of a big cabinet looks wrong on a telephone.
13. **Louvres:** the distance between slats must be larger than the height of a slat, or they touch and `join` refuses them. Put a black plate behind them, not an open hole.
14. **Look at a hanging thing from its own height.** A lamp with its pivot at the ceiling plate lies below the ground of the usual picture, and half of it is missing there.

### A New Paint on a Finished Model

- Keep the shape, the nodes and the clips. Cut the triangles along the edges of the new colour areas, and give the inside a second material with a texture that repeats. A field of tiles stays sharp this way at any distance; a repaint of one big picture does not.
- Each colour area must be a convex outline. Split an L or a bay into two outlines, or the cut runs across the hull.
- A cut puts new corners on one side of an edge only. Afterwards insert them into the neighbour triangle too, and unite corners closer than 0.03 mm. Then count open edges: the number must be the same as before the paint.
- Compare old and new file by name: nodes, places, clips, overall size. Only materials and triangles may differ.
- Keep the old export in a folder beside it until the owner has seen the new one.

### A Turned Ring With a Hole

A `revolve` profile that does not touch the axis must come back to its first point: repeat that point at the end. Left open, the profile is closed over the axis, and a wheel or a collar turns into a solid disc.

### Walls That Lean: Cabins, Towers, Hoods

Draw each wall flat, with its openings (`extrude2d(outline, 0, t, holes=[...])`), paint it there, then turn it into place. The frame, the glass and the door use the same turn, so all of them stay parallel. Let a tube or an angle cover the corner where two walls meet; do not try to mitre them. Keep two walls that share a plane 3 to 4 mm apart.

### Parts That Are Meant to Reach Into Each Other

`join()` refuses shells that overlap, and that is right for machines: union them or leave a gap. Where the overlap is meant and hidden, such as roots in the foot of a trunk or separately baked pieces of one body, say `join(a, b, overlap=true)`. Do not use it to silence the message for two plates in one plane: they flicker.

## 11. Before You Hand Over

1. `WT=ok NM=0` for every part; no `left sharp` or `clamped` in the log where you wanted a bevel.
2. `--critique`: `PART_INTERSECTION` only where parts are meant to sink in; no `Z_FIGHT`.
3. `clearance` says `CLEAR` for doors, keys and lids, also on copies turned by 5 degrees and fully open.
4. From the real distance, `marmor render --scene --eye X,Y,Z --look X,Y,Z --fov 60 --size 1920x1080 --out near.png`: edges draw a thin line of light. If not, the bevels are too small.
5. `--view iso+clay`: no smudges, no facets.
6. `marmor render --scene --view front --scale 200 --size 800x800 --mode mask --out mask.png`: you can still tell what it is.
7. Every part is held by something you can point at.
8. **From angles nobody uses:** along each face, from below, from behind. A mark on a knob hung 2 mm in the air and never showed from the front.
9. **Lint once more after the last small change.** A new chamfer had put 19 cm² of a motor cup 0.18 mm in front of the bore it sits in; no picture showed it. Let such a bore end in the middle of the wall that hides it.

| You see | Cause | Fix |
|---|---|---|
| `left sharp` or `clamped` | The band does not fit beside another | Smaller width, or bevel the pieces before joining |
| A bevel opens a gap to the part next to it | `sharp` also took the inner corner where the neighbour sits | `bevel("convex", ...)`, or bevel first and cut the seat afterwards |
| `imprint` leaves slivers | The drawn line runs along a crease of the mesh | Move the line 1 mm off the crease, or end it on a corner |
| A cylinder made by a macro points the wrong way | A parameter named `x` also replaces the `x` in `axis=x` | Call it `cx` |

## Sources

- Hard edges, UV borders, bakes: [Marmoset, baking](https://docs.marmoset.co/?p=1383), [Polycount, hard edges and vertex counts](https://forums.polycount.com/discussion/107196/youre-making-me-hard-making-sense-of-hard-edges-uvs-normal-maps-and-vertex-counts)
- [80 Level, mid-poly workflow](https://80.lv/articles/creating-assets-within-the-mid-poly-workflow-in-ue5/); bevels as a trim sheet: [GDC 2015, The Ultimate Trim](https://gdcvault.com/play/1022323/The-Ultimate-Trim-Texturing-Techniques)
- [OpenSubdiv, modeling tips](https://sources.debian.org/src/opensubdiv/3.6.0-3/documentation/mod_notes.rst)
- Protolabs: [moulding](https://protolabs.com/services/injection-molding/plastic-injection-molding/design-guidelines), [ribs](https://www.protolabs.com/resources/design-tips/9-mistakes-to-avoid-when-designing-injection-molded-parts/), [sheet metal](https://protolabs.com/services/sheet-metal-fabrication/design-guidelines)
- [DIN EN ISO 4762 screws](https://fasten.it/norms/norm/din_en_iso_4762), [spanner sizes](https://en.wikipedia.org/wiki/ISO_metric_screw_thread), [ISO 273 bolt holes](https://www.iso.org/standard/4183.html), [car panel gaps](https://autos.yahoo.com/bob-lutz-talks-panel-gaps-153000545.html)
- Large, medium, small and rest areas: [S. Yang, 1-2-3 composition](https://steveyang.readthedocs.io/Modeling/123/), after lessons by N. Blevins
- Bevel pixels, vertex counts, normal errors, crease radii: measured with Marmor
