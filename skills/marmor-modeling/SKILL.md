---
name: marmor-modeling
description: Hard-surface and product modelling in Marmor - choosing the right primitive for each shape, order of operations, booleans that do not fail, panel gaps, lids, hollow housings, body shells from cross-sections, cables and pipes, fits between parts, splitting a design into named parts, fast scripts for detailed models and parts for 3D printing. Use when the user asks for a mechanical part, enclosure, device, furniture, weapon prop, vehicle body or any detailed object, or when a boolean fails, a mesh is not watertight, bevels break, parts flicker or intersect, or a script is slow.
---

# Modelling in Marmor

The language itself is in the core `marmor` skill. This one is about how to build things so that they look designed, stay watertight and rebuild fast.

## 1. Which Shape From What

| Shape | Use | Not |
|---|---|---|
| Anything with a constant outline (plate, bracket, side of a frame, gasket) | `extrude2d(outline, z0, z1, holes=)`, up to 512 holes. A pegboard or a perforated pipe: drill them all with one `cut(cyl(...), at=[...])` | A box with many cuts |
| Anything turned (knob, bottle, wheel, lens, nozzle) | `revolve([(r, z), ...], segs=)` with the whole profile, steps and grooves included. For a ring, repeat the first point at the end, or the profile closes on the axis | A stack of cylinders joined by `add` |
| Body or housing whose section changes (car body, grip, hull, helmet) | `loft` with sections of the same point count, so corners run through as lines | Many boxes |
| Cable, hose, rail, handle, frame of tubes | `tube(fillet_path(points, r), r=)` | One `cyl` per straight |
| Soft joints, organic lumps (anything that grew or eroded: `marmor-organic`) | `add(b, blend=r)`, `sdf` (`--topic procedural`) | A bevel on a boolean seam |
| Rows of the same thing | `at=[...]` in one `cut` or `add`, or `array`, `radial` | One line per bolt |

## 2. Order of Operations

1. **Big outline**, checked against the drawing (`marmor-reference` skill).
2. **Large round edges** of the body: `bevel(vertical, 8, 4)`.
3. **Hollow it**, with `shell(t)` or by cutting a smaller copy.
4. **Openings and pockets**, all cuts of one kind in one call.
5. **Bosses, ribs, small add-ons.**
6. **Small edge bevel over everything**, last: `bevel(sharp, 0.4, 2)`. Real objects have no sharp edges, and light needs them to draw a highlight.
7. Materials or paint.

Shading needs no step of its own: beside a bevel, big faces stay exactly flat. `average_normals(mode="face_area")` is for imported meshes and for shapes that were smoothed; on Marmor's own bevels it tilts flat faces by 1 to 4 degrees.

A bevel before the cuts leaves the new edges sharp; a large one after the cuts runs into the holes. If a bevel is too wide for a corner, the log says `clamped to ...`: make it smaller, or bevel fewer edges, `bevel("sharp and z>0.1", ...)`.

## 3. Booleans That Work

- **Cutters stick out** of the part on every open side. **Joined parts sink in** by a little (2 % of their size). Two faces in the same plane are the usual reason for a failure.
- **`surfaces meet almost tangentially`:** two faces lie nearly on each other. Move one so that they clearly overlap or clearly miss.
- **`non-manifold result`:** the message gives the place. Look for a cutter that ends exactly on an edge, two cylinders with the same radius on one axis, or parts that touch along a line.
- **Give round things that meet different segment positions:** turn one by half a segment, or their edges coincide.
- **A gap is as good as a join.** Lettering, badges, screws and trim can sit 0.03 mm (or a thousandth of the part) in front of the surface as shells of their own. Nobody sees the gap and nothing can fail.
- `join(b)` keeps separate shells in one part and refuses overlaps, `add(b)` fuses them. `add(b, material_mode="transfer")` keeps each piece's own material and paint.

- **`join` takes 64 parts at most,** none of which overlap. More keys, bolts or teeth: two parts, or `add` them in groups first.
- **A closed `revolve` outline that does not touch the axis ends on its first point,** or the ring cuts itself.
- **Bevel a plate before the cuts.** For a pressed edge use a cutter that gets narrower downwards (`loft` of two outlines): its slope is the bevel.
- **Thin diagonal lines on a flat bevelled plate are folded faces,** not paint. `bevel(top, ...) | bevel(bottom, ...)` does without them where `bevel(vertical, ...) | bevel(sharp, ...)` had them.
- **Do not name a part `top` or `front`:** the name then hides the word for the face, and `faces=top` fails.
- **Rows of points from a script (`sheet`, `polyhedron`) that cross themselves:** mostly at the rim, where the points lie closer together than the noise is high. Let noise and steps fade out over the last 5 %. End rings that get a lid stay round and flat. Write metres with five places: with three a fine mesh rounds to 1 mm and crosses itself.
- **Test each fine shell alone** before you join it to the rest. One folded barnacle stopped a whole body after two minutes.

## 4. Housings: Two Halves, Seam, Openings, Posts

```marmor
units("mm")
_out = box(120, 40, 70) | bevel(vertical, 8, 4) | bevel("top_rim or bottom_rim", 2, 2)
_case = _out | cut(box(115, 35, 65) | bevel(vertical, 5.5, 4))
_rear = box(200, 100, 100) | move(0, 48, 0)
_seam = box(130, 0.8, 80) | cut(box(118.4, 2, 68.4)) | move(0, -1.6, 0)
_post = cyl(4, 16, segs=24) | cut(cyl(1.5, 24, segs=16)) | rot(90, 0, 0)
_vent = cyl(2, 20, segs=16) | rot(90, 0, 0)
back = _case | intersect(_rear) | cut(_seam) | add(_post, at=[(-48, 10, 0), (48, 10, 0)])
front = _case | cut(_rear) | cut(box(70, 20, 26, at=(-14, -20, 12)))
  | cut(_vent, at=[(28 + 6*(i - 3*floor(i/3)), -20, 20 - 6*floor(i/3)) for i in range(12)])
```

- **Same cutter, twice:** `intersect(_rear)` for one half, `cut(_rear)` for the other. They always fit.
- **The seam line** is a shallow groove of 0.8 mm. Without it two halves look like one block.
- **Wall 2 to 3 mm** on hand-held things. The inner corner radius is the outer one minus the wall.
- A window shows the inside: model at least a dark back plate, a circuit board or a lens behind it.

## 5. Panels, Lids and Doors: One Skin, Even Gaps

Build the whole surface once and cut the panel out of it. The panel is the skin inside an outline; the opening is the same outline, a little larger.

```marmor
_skin = box(1.6, 3, 0.5) | bevel(vertical, 0.25, 6) | bevel("top_rim", 0.02, 2)
_line = box(0.9, 1.1, 1, at=(0, -0.8, 0)) | bevel(vertical, 0.12, 5)
_gap = box(0.92, 1.12, 1, at=(0, -0.8, 0)) | bevel(vertical, 0.13, 5)
body = _skin | cut(_gap | intersect(box(3, 3, 0.1, at=(0, -0.8, 0.25))))
lid = _skin | intersect(_line | intersect(box(3, 3, 0.2, z0=0.205))) | bevel(all, 0.008, 2)
clearance(lid, body)
```

`CLEAR min_dist=0.0050` proves that the lid is loose. Gap widths that look right: 0.2 to 0.4 mm on small devices, 0.5 to 1 mm on appliances, 4 to 6 mm on cars, 10 mm and more on old machines and buildings.

For a panel that is only a line, cut a groove: `groove` in `--topic topo`, or `imprint(outline, tag="p")` and then `inset("tag:p", w, depth=-d)`.

## 6. Bodies From Sections

```marmor
def sec(w, h, z) = [(-w, z), (w, z), (w*0.96, z + h*0.55), (w*0.7, z + h), (-w*0.7, z + h), (-w*0.96, z + h*0.55)]
_solid = loft([(-1.6, sec(0.62, 0.42, 0.34)), (-0.9, sec(0.78, 0.56, 0.28)), (0.2, sec(0.8, 0.62, 0.26)), (1.2, sec(0.76, 0.58, 0.3)), (1.6, sec(0.6, 0.44, 0.38))]) | rot(90, 0, 0)
_inner = loft([(-1.57, sec(0.59, 0.36, 0.37)), (-0.9, sec(0.75, 0.5, 0.31)), (0.2, sec(0.77, 0.56, 0.29)), (1.2, sec(0.73, 0.52, 0.33)), (1.57, sec(0.57, 0.38, 0.41))]) | rot(90, 0, 0)
hull = _solid | cut(_inner) | cut(box(0.8, 0.9, 1, at=(0, 0.2, 1))) | bevel(sharp, 0.012, 2)
```

- **Same number of points in every section**, in the same order. Then each corner becomes a clean line along the body.
- One macro makes all sections; a hollow body is the same call with the numbers pulled in by the wall thickness.
- Put sections where the shape changes direction, not at even distances.
- `loft` runs along z. `rot(90, 0, 0)` lays it down with the first section to the back.
- For a smooth body subdivide a quad cage instead: `marmor-topology` skill, section 4.

## 7. Cables, Pipes, Straps

```marmor
units("mm")
_path = fillet_path([(0, 0, 0), (0, 0, 40), (50, 0, 40), (50, 30, 40)], 12)
hose = tube(_path, r=4, segs=16)
clips = pipe(5.4, 3.9, 3) | rot(0, 90, 0) | array(2, (18, 0, 0), union=false) | move(16, 0, 40)
_n = path_length(_path)
```

- Always round the corners (`fillet_path`); a tube with sharp bends looks broken.
- End a cable **inside** something: a socket, a grommet, a clamp. Loose ends are the first thing people notice.
- Ribs of a corrugated hose are rings along the path, or a normal map. Real rings cost triangles: use them only close to the camera.

## 8. Many Parts, Fast Scripts

- **Materials first, one line each,** then use them by name. A colour is then one edit instead of twenty:

  ```marmor
  steel = mat("steel", color=(0.36, 0.37, 0.38), metallic=0.8, roughness=0.5)
  cream = mat("cream", color=(0.80, 0.77, 0.69), roughness=0.7)
  body = box(1.2, 1.3, 1.2) | bevel(all, 0.02, 2) | cream
  caps = [box(0.2, 0.2, 0.2, at=(x, y, 0.55)) for x in [-0.55, 0.55] for y in [-0.6, 0.6]] | bevel(sharp, 0.04) | steel
  ```

- **One name per thing** that has its own material, moves, or may be hidden: `case`, `door`, `key_play`. Helpers start with `_`.
- **Unite small pieces with each other first**, about seven at a time, then add the result to the big body once. Six bolts added one by one to a 20,000-triangle ball took four times as long as one joined group, and the difference grows with every bolt. A machine of 300 pieces: 50 seconds one by one, 7 in groups of 14.
- **Holes:** all in one `cut(..., at=[...])`. 100 small holes in a plate take under 2 seconds, 300 about 17. For a large grille paint the holes, or use a cut-out strip (`marmor-environments` skill).
- **Segments by size:** 12 for bolts, 16 to 24 for knobs, 32 to 48 for what the eye rests on.
- A script may make 16,384 macro calls. Generate long scripts with a small program of your own, and keep one macro per finish.
- **Work on one part:** keep the others out while you change it. Check the whole scene at the end.

## 9. Details That Make It Look Real

Seams between parts, screws where something is held, a rubber foot under everything that stands, vents where it gets hot, a label at the back, a hinge that could turn, a cable that comes from somewhere. Ask of every part: how was it made, how is it fastened, how is it opened? Then model that.

**A short script is a first pass, not the result.** In a blind comparison (goblet, chandelier, throne; December 2026) models from Marmor lost to longer Blender scripts mostly because they stopped earlier. When the big shapes stand, look at them close up and add a second pass:

- **Every plain area gets a job:** a moulding, a row of beads, an inlay, carving, studs, a second step in the profile. Rows cost one line with `at=[...]`, `radial` or `inst`.
- **Round things that fill the picture need `segs=64` to `96`.** At the default 32 the outline of a bowl or a column shows its corners. Leave `smooth()` off: parts are smooth up to 30 degrees by themselves, and `smooth()` also blends the shading over hard edges, so a perforated pipe looks fluted. `tris=` in the report says what is left of the budget.
- **Ornaments follow the surface they sit on.** A flat leaf on a round bowl stands off at both ends: bend it, or build it in pieces, and sink it in by a few percent. `FLOATING_PART` in the report names a piece that touches nothing and gives the move that seats it.
- **Dark is not black.** Iron, oak and leather below about 0.12 in every channel lose their shape in any light. Start at 0.2 to 0.3 and let roughness do the rest.

Sizes that are often wrong: M3 screw head 5.5 mm, USB-C 9 x 3.2 mm, key travel 2 to 4 mm, door handle 1.05 m above the floor, table 0.74 m, seat 0.45 m, wheel nut 17 to 21 mm across the flats.

## 10. For 3D Printing

`units("mm")` first; walls 1.2 mm or more; `segs=64` on bores that must fit; 0.2 mm gap on each side for a sliding fit; chamfers instead of round edges on the underside; no overhang over 45 degrees without support. Export `.3mf` (it carries the unit). No paint and no `game_ready`.

## 11. Check

| Check | Good |
|---|---|
| Every part line | `WT=ok NM=0`; `size=` is what you planned |
| Something that should stand by itself (a helmet, a bag, a stone) | It lies on the largest downward face of its convex hull. Measure that face and turn it level; by eye a slanted collar stayed 15 degrees off |
| `--critique` (MCP: `inspect({lint: true})`) | No `PART_INTERSECTION` except parts meant to sink in, no `Z_FIGHT`, no `FLOATING_SHELL` and no `FLOATING_PART` you did not intend |
| `clearance(a, b)` for everything that opens or slides | `CLEAR` |
| `--view quad`, then `iso` at 1000 px | Compare with the picture or the plan |
| `--view iso+wire` | No fans across curved faces: `marmor-topology` skill |
