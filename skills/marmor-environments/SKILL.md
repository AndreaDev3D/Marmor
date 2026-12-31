---
name: marmor-environments
description: Buildings, rooms, halls, streets and terrain in Marmor that stay sharp when a player walks up to them, with tiling materials, trim sheets, modular kits, walkable doorways and stairs, and checks from a player's eye height. Use when the user asks for a building, interior, corridor, hangar, warehouse, level, modular kit, street, terrain or any large walkable structure, or says a big model is blurry up close, repeats too visibly, blocks the player at a door or costs too many draw calls.
---

# Large Environments in Marmor

`game_ready` gives a model one texture atlas. That suits a crate and ruins a building: a hangar with about 4,000 m² of surface on one 4096 px atlas got 40 to 60 pixels per metre and was blurred for anybody closer than about 20 m. It would need about sixty such atlases. The cure is textures that repeat.

## 1. First Decision: How Many Pixels per Metre, and From What

A surface looks sharp from `935 / (pixels per metre)` metres (1080p screen, 60 degrees from top to bottom; for 1440p multiply by 1.33, for 4K by 2).

| Pixels per metre | Sharp from | Good for |
|---|---|---|
| 64 | 14.6 m | Skyline, buildings nobody can reach |
| 128 | 7.3 m | High roofs, far cliffs |
| 256 | 3.7 m | Ceilings, terrain, upper walls |
| **512** | **1.8 m** | **Walls and floors (the eye is 1.65 m above them): the normal target** |
| 1024 | 0.9 m | What the player leans over: counters, consoles, hero doors |

| Surface | Use | Why |
|---|---|---|
| Floor, wall, roof, road, terrain | `tile_sheet` + `uv_tile` | Costs the same for 10 m² or 10,000 m² |
| Long and narrow: rail, beam, frame, skirting, straight pipe, row of panels, stripe | `trim_sheet` + `uv_trim` | One texture dresses dozens of parts |
| Prop, machine, sign, lamp: up to about 15 m² in all | Paint; `game_ready` puts it in the atlas | At 512 px per m a 2048 px atlas holds at most 16 m² |

**Budget for a normal building:** two to four tiles, one trim sheet, one small atlas. Sharpness is `resolution / size`, so `size=1, resolution=512`, `size=2, resolution=1024` and `size=4, resolution=2048` are equally sharp. The larger one repeats less often and costs more: 4, 16 and 64 MB of memory before compression, and about 1, 2 and 8 s to bake. Judge the look at 512, then raise both numbers.

## 2. Tiling Materials

`tile_sheet` photographs the middle of a painted sample. `uv_tile` lays it on a part at real size, by position in the model, so neighbours continue each other.

```marmor
units("m")
_brick = box(1.2, 0.1, 1.2) | smart_mat("brick", scale=1.3, dirt=0) | dirt(0.3, bottom=0)
_paving = box(1.2, 1.2, 0.06, z0=0) | cut(box(0.012, 2, 0.03), at=[(-0.5,0,0.06), (0,0,0.06), (0.5,0,0.06)])
  | cut(box(2, 0.012, 0.03), at=[(0,-0.5,0.06), (0,0,0.06), (0,0.5,0.06)]) | bevel("top_rim", 0.004, 1)
  | mat("paving", color="#8C8A84", roughness=0.85) | paint("#7A7871", mask="noise", amount=0.5, scale=0.08, opacity=0.5)
tile_sheet("brick", "_brick", size=1, resolution=512)     # real work: size=4, resolution=2048
tile_sheet("paving", "_paving", size=1, resolution=512)
ground = box(12, 5, 0.2, at=(0, -2.5, -0.1)) | uv_tile("paving")
bay_A = box(4, 0.3, 4, z0=0.4, at=(-4, 0.15, 0)) | uv_tile("brick")
bay_B = box(4, 0.3, 4, z0=0.4, at=(0, 0.15, 0)) | cut(box(1.2, 1, 1.5, z0=1.4)) | uv_tile("brick", tint="#F0E8E0")
bay_C = box(4, 0.3, 4, z0=0.4, at=(4, 0.15, 0)) | uv_tile("brick")
plinth = box(12, 0.54, 0.4, z0=0, at=(0, 0.03, 0)) | uv_tile("paving", offset=(0, 0.1))
pier_1 = box(0.5, 0.2, 4, z0=0.4, at=(-2, -0.1, 0)) | uv_tile("paving")
pier_2 = box(0.5, 0.2, 4, z0=0.4, at=(2, -0.1, 0)) | uv_tile("paving")
texel_density()
```

The sample:
- **Longer and higher than `size`.** An upright sample is seen from the front, a flat one from above.
- **Joints, ribs and bolts repeat after `size`:** spacing 0.25, 0.5 or 1 for a 2 m sheet, with one on each edge of the picture. Noise and straight patterns are fitted for you; angled stripes are not, so use `scale = size * cos(angle) / n` with a whole `n`.
- **No dirt gradient on upright samples:** `smart_mat(..., dirt=0) | dirt(0.3, bottom=0)`. The usual bottom dirt draws a line at every repeat. The exception is a wall lower than the sheet: `size=4` on a container 2.9 m high never repeats upwards, so its sheet may carry rust at the foot and streaks below the top. Use `offset=(x, 0)`, sideways only, and height 0 of the model is the foot of the picture.
- From the user's own picture: `tile_sheet("brick", color_map="brick.png", size=2)`; `size` is the width it shows in reality.

Hiding the repeat, cheapest first:
1. **No landmarks.** One dark stain becomes a row of identical stains. Keep contrast low and noise fine (`scale` 0.05 to 0.1); put the drama into props.
2. **Shift** a bay by whole joints: `offset=(1, 0)`, in metres.
3. **Break the surface** with piers, plinths, pipes and doors every 4 to 6 m.
4. **Tint** every second bay: `tint="#F0E8E0"`. It multiplies the colour; `#D8CFC0` already looks like another material. Each tint is one more draw call.
5. **Grime by vertex colour**, no draw call: `kit_wall_LOD0 = kit_wall_LOD0 | vcolor("grime", expr="(min(1, 0.55+0.3*z), min(1, 0.55+0.3*z), min(1, 0.5+0.3*z))")` after `game_ready`, which drops earlier colours. The asset must be one single part with rows to colour: `| loop_cut((0.15, -0.1, 1.5), cuts=5)` on the kit wall of section 4.

**Never paint, dirty or letter a part that wears a sheet.** It loses the sheet and goes into the atlas: lettering on a 20 m wall took that wall from 512 to 51 px per m (1024 px atlas). The log warns about it. Put lettering on a thin plate in front.

## 3. Trim Sheets

A trim sheet is a stack of strips, each repeating along its length. Model every strip at real size along x, longer than `size`, detail facing -Y.

```marmor
units("m")
_bolt = cyl(0.012, 0.02, segs=8) | rot(90, 0, 0)
_panel = box(2.2, 0.04, 0.9) | cut(box(0.012, 0.03, 2), at=[(-1,-0.02,0), (0,-0.02,0), (1,-0.02,0)])
  | add(_bolt, at=[(-0.875 + 0.25*i, -0.02, 0.4) for i in range(8)]) | add(_bolt, at=[(-0.875 + 0.25*i, -0.02, -0.4) for i in range(8)])
  | bevel(sharp, 0.004, 1) | smart_mat("painted_steel", color="#4F6E80", wear=0.2, rust=0, dirt=0.3, scale=2)
_beam = box(2.2, 0.04, 0.24) | bevel(sharp, 0.012, 2) | smart_mat("painted_steel", color="#3E464C", wear=0.25, rust=0, dirt=0.3, scale=2)
_skirt = box(2.2, 0.04, 0.16) | bevel(sharp, 0.01, 2) | smart_mat("rubber", dirt=0.4, scale=2)
_rail = box(2.2, 0.05, 0.1) | bevel(sharp, 0.018, 3) | smart_mat("galvanized_steel", rust=0, dirt=0.3, scale=2)
_hazard = box(2.2, 0.02, 0.12) | mat("hazard", color="#D9A021", roughness=0.6) | paint("#22262A", pattern="stripes", scale=2*cos(pi/4)/8, width=0.5, angle=45)
trim_sheet("metal", ["_panel", "_beam", "_skirt", "_rail", "_hazard"], size=2, resolution=512)   # 1024 gives 512 px per m
def row(strip, z, h, d, o=0) = box(6, d, h, z0=z) | uv_trim("metal", strip, offset=o)
skirt = row("skirt", 0, 0.16, 0.26)
panel_low = row("panel", 0.16, 0.9, 0.2)
rail = box(6, 0.3, 0.1, z0=1.06) | uv_trim("metal", "rail", faces="front or back") | uv_trim("metal", "beam", faces="not (front or back)") | bevel(sharp, 0.018, 2)
panel_high = row("panel", 1.16, 0.9, 0.2, 1)
stripe = row("hazard", 2.06, 0.12, 0.22)
top = row("beam", 2.18, 0.24, 0.3)
post = box(0.24, 0.36, 2.5, z0=-0.05) | array(3, (3, 0, 0)) | move(-3, 0, 0) | uv_trim("metal", "beam")
texel_density()
```

- **A strip always fills the height of the face, so build in rows as high as your strips.** A 0.9 m panel on a 1.8 m face is half as sharp, its bolts are twice as large and its joints miss the neighbours'. Marmor warns only above 2 times.
- **What goes on it:** panel (0.6 to 0.9 m high), beam (0.24 to 0.3), vent (0.3), skirting (0.15), hazard or sign stripe (0.12), rail (0.1), pipe. The heights plus small gaps must fit into `size`; the log prints the free share. When it is full, raise `size` and `resolution` together.
- **Straight pipes and handrails:** the strip wraps once round, so its height is `2 * pi * r` (0.18 m for r = 0.028). Map every bar **before** joining, as `railing` in section 6 does; mapped after joining, the strip was enlarged 4 to 16 times. It follows bent pipes too.
- **Far railings, gratings, fences:** `trim_sheet(..., cutout=true)` turns the gaps into holes, so a flat box of 12 triangles looks like a whole railing.

### Repeat the detail, not the pixels: strips on a large thing

A tent, a sail, a hull or a long wall is so large that its one texture has 2 to 5 pixels per centimetre. A seam painted into it is a blur, and a 4K or 8K texture only moves the blur a little. Lay the detail on top instead, as a thin strip that wears one small, sharp piece again and again:

| On a storm tent 2.6 m long | Pixels per cm on the seam | Memory |
|---|---|---|
| Seam painted into the common 4096 texture | 5 | 448 MB with all maps and levels |
| Strip with a 512 sheet that repeats every 12.8 cm | 40 | 5 MB more, one draw call more |

1. **Model one short piece at real size** along x, facing -Y: the hem with its fold, the stitches as real small rods, the teeth of a zip. Choose `size` as a multiple of every step on it (stitches every 0.8, teeth every 0.4: `size=12.8`), or the pattern breaks at each repeat. All pieces of one model share one sheet, so they cost one draw call together.
2. **Lay a ribbon of quads on the surface**, 0.1 to 0.4 cm above it, its long edges lower than its middle so that no side wall shows. It has to follow the *faces* of the surface, not the ideal curve: take the same rows, and between two columns the straight line. A ribbon on the ideal curve dives in and out.
3. **`uv_trim("sheet", "strip", along="grid")`** runs the strip along the ribbon however it bends. The other ways judge each surface by its direction, and on a curved ribbon some stretches come out turned and enlarged ten times. Give a closed thin ribbon a tag for its top and use `faces="tag:top"`.
4. Give the ribbon the same `vgroup()` or weights as the surface below, and it folds with it.
5. `game_ready` leaves strips as they are and says `shared sheets kept`. No paint on them afterwards: that sends them back into the bake.

```marmor
units("cm")
_band = box(26, 0.12, 3.2) | mat("tape", color="#75734F", roughness=0.95) | paint("#5F5E43", opacity=0.6, mask="noise", amount=0.45, scale=3)
_row = cyl(0.085, 0.52, segs=8) | rot(0, 90, 0) | array(32, (0.8, 0, 0)) | move(-12.4, -0.08, 0) | mat("thread", color="#B9B08A", roughness=0.8)
_seam = join(_band, (_row | move(0, 0, 0.8)), (_row | move(0, 0, -0.8)))
trim_sheet("sewing", ["_seam"], size=12.8, resolution=512)
R = 60
def arc(r, a) = (r*sin(a*pi/180), r*cos(a*pi/180))
cloth = extrude2d([arc(R, a) for a in range(-60, 61, 6)] + [arc(R - 1, a) for a in range(60, -61, -6)], -40, 40) | rot(90, 0, 0) | smooth(40) | mat("canvas", color="#7D7B5A", roughness=0.95) | paint("#66664A", opacity=0.6, mask="noise", amount=0.45, scale=26)
_p = [(arc(R + [0.05, 0.3, 0.05][j], a)[0], 1.6*(j - 1), arc(R + [0.05, 0.3, 0.05][j], a)[1]) for a in range(-60, 61, 6) for j in range(3)]
seam = polyhedron(_p, [[k*3 + j, k*3 + 3 + j, k*3 + 4 + j, k*3 + 1 + j] for k in range(20) for j in range(2)]) | uv_trim("sewing", "seam", along="grid")
game_ready(target_tris=1200, texture_size=1024, name="cloth", collision="none")
```

**Large walls and floors work the same way round:** the wall wears a tile that repeats (section 2), which is sharp but looks stamped. Break the pattern with things on top: a strip along the foot and the top, a patch, a crack, a repaired plate, a stain, a sign, each a thin piece 0.2 to 0.5 cm in front of the wall. A handful of different ones, turned and spaced unevenly, hides the repeat of a whole hall. `trim_sheet(..., cutout=true)` gives pieces with holes and torn edges. Do not use `decal()` or `paint()` on the wall itself for this: a part that wears a sheet and gets paint is baked again and loses its sharpness.

**When to use what:** repeats along a line (seams, welds, zips, rivets, cables, kerbs): strip. Repeats over an area (cloth weave, brick, concrete): tile. Once only (a number, a scar): the common texture or one small piece on top. Seen from more than 5 m only: paint it into the texture, a strip is wasted there.

## 4. A Modular Kit

1. **Grid:** 4 m (or 2) wide, storey 3 m. It must be a whole multiple of the tile's `size`, or the pattern breaks at every joint.
2. **Origin:** build each piece with its left grid point at the world origin and the floor at z = 0; that becomes the pivot. Do not use `pivot()`: `game_ready` then treats the piece as a moving part and leaves it out of the collision shape.
3. **Posts on the grid points, panels between them.** Posts hide corners and T-junctions. Pieces touch edge to edge: overlapping in one plane flickers, a gap lets light through.
4. **Names:** `kit_wall`, `kit_door`, `kit_window` (four boxes round the opening), `kit_post`, `kit_floor`, `kit_roof`.

```marmor
units("m")
_brick = box(1.2, 0.1, 1.2) | smart_mat("brick", scale=1.3, dirt=0) | dirt(0.3, bottom=0)
_edge = box(1.1, 0.03, 0.3) | bevel(sharp, 0.01, 2) | smart_mat("painted_steel", color="#3E474F", wear=0.25, rust=0, dirt=0.3, scale=1)
tile_sheet("brick", "_brick", size=1, resolution=512)
trim_sheet("trim", ["_edge"], size=1, resolution=256)
post = box(0.3, 0.3, 3, z0=0) | uv_trim("trim", "edge")
wall = box(3.7, 0.2, 3, z0=0, at=(2, 0, 0)) | uv_tile("brick")
door_L = box(1.3, 0.2, 3, z0=0, at=(0.8, 0, 0)) | uv_tile("brick")
door_R = box(1.3, 0.2, 3, z0=0, at=(3.2, 0, 0)) | uv_tile("brick")
door_T = box(1.1, 0.2, 0.8, z0=2.2, at=(2, 0, 0)) | uv_tile("brick")
game_ready(parts=["post"], name="kit_post", lods=[1.0], collision="box", ao_map=false)
game_ready(parts=["wall"], name="kit_wall", lods=[1.0], collision="box", ao_map=false)
game_ready(parts=["door_L", "door_R", "door_T"], name="kit_door", lods=[1.0], collision="convex_parts", ao_map=false)
```

One `.glb`, three assets, the sheets stored once; the engine places them. `ao_map=false`, because a piece alone cannot know the shadows of its future neighbours: those come from the engine (section 8). **Test the snapping first:** name the pieces `_wall`, `_post`, ..., replace the `game_ready` lines by a small layout such as `inst(_wall, name="wall_E", at=[(8,0,0), (8,4,0)], rot=[(0,0,90), (0,0,90)])` and run `marmor lint`; good is no `Z_FIGHT` and no `GRAZING_GAP`. Give every `inst` its own `name=`; unnamed ones of the same piece are called `_wall`, `_wall_2`, ..., which tells nobody where they stand. `game_ready` refuses scenes with `inst`.

## 5. A Room a Player Can Walk Through

Common practice for a first-person player 1.8 m tall and 0.6 to 0.7 m wide, eyes at 1.6 to 1.7 m:

| Thing | Size | Thing | Size |
|---|---|---|---|
| Doorway | 0.9 to 1.2 m clear, 2.1 m or higher | Stairs | rise 0.18, tread 0.28 m |
| Corridor | 1.5 m, 2.5 m to pass others | Ramp | up to 30 degrees |
| Ceiling | 2.7 to 3 m, halls 5 m and more | Railing | 1.0 to 1.1 m |

```marmor
units("m")
_plaster = box(1.1, 0.1, 1.1) | mat("plaster", color="#A9A294", roughness=0.9) | paint("#958E80", mask="noise", amount=0.5, scale=0.06, opacity=0.35)
_slabs = box(1.2, 1.2, 0.04, z0=0) | cut(box(0.01, 2, 0.02), at=[(-0.5,0,0.04), (0,0,0.04), (0.5,0,0.04)]) | cut(box(2, 0.01, 0.02), at=[(0,-0.5,0.04), (0,0,0.04), (0,0.5,0.04)])
  | mat("slab", color="#5F6468", roughness=0.55) | paint("#51565A", mask="noise", amount=0.5, scale=0.06, opacity=0.5)
_frame = box(1.1, 0.03, 0.2) | bevel(sharp, 0.004, 2) | smart_mat("painted_steel", color="#B8862B", wear=0.35, dirt=0.3, scale=1)
tile_sheet("plaster", "_plaster", size=1, resolution=512)
tile_sheet("slabs", "_slabs", size=1, resolution=512)
trim_sheet("trim", ["_frame"], size=1, resolution=512)
def wall(sx, sy, h, x, y, z=0) = box(sx, sy, h, z0=z, at=(x, y, 0)) | uv_tile("plaster")
floor = box(4.4, 9, 0.2, at=(0, 4.3, -0.1)) | uv_tile("slabs")
ceiling = box(4.4, 6.4, 0.2, z0=2.8, at=(0, 3, 0)) | uv_tile("plaster", tint="#D8D8D8")
side_L = wall(0.2, 6, 2.8, -2.1, 3)
side_R = wall(0.2, 6, 2.8, 2.1, 3)
back = wall(4.4, 0.2, 2.8, 0, -0.1)
end_L = wall(1.65, 0.2, 2.8, -1.375, 6.1)      # the end wall is three boxes round the opening
end_R = wall(1.65, 0.2, 2.8, 1.375, 6.1)
end_T = wall(1.1, 0.2, 0.6, 0, 6.1, 2.2)
def post(sx, sz, x, z) = box(sx, 0.26, sz, z0=z, at=(x, 6.1, 0)) | uv_trim("trim", "frame")
frame_L = post(0.1, 2.17, -0.5, 0)
frame_R = post(0.1, 2.17, 0.5, 0)
frame_T = post(1.2, 0.15, 0, 2.17)
sign = box(0.7, 0.02, 0.2, at=(0, 5.985, 2.5)) | smart_mat("hard_plastic", color="#1F5F3A") | text_decal("EXIT 02", size=0.1, color="#eeeeee")
lamp = box(0.12, 1.6, 0.04, at=(0, 3, 2.78)) | mat("lamp", color="#FFF6E0", emissive="#FFF1D0", emissive_strength=3)
game_ready(target_tris=3000, texture_size=512, lods=[1.0], collision="convex_parts", name="room")
_walk = box(0.7, 7, 1.8, z0=0.02, at=(0, 4.5, 0))     # the space a player sweeps on the way out
clearance(_walk, room_collision)
```

- **Walkability test:** sweep a box as wide and tall as the player along each route, 2 cm above the floor. `CLEAR` is good, `INTERSECTING` means an invisible wall.
- **One named part = one convex hull**, holes filled. A wall with a door cut into it closes the door; an `array` of six posts becomes a solid wall. Use three boxes, and `separate("posts")` before `game_ready`.
- **A finished wall with a hole:** cut it up afterwards, `left = _whole | intersect(box(...))`, the same for `right` and `top`. Sheets and paint stay on the pieces, and the cuts do not show.
- **Stairs** as one part become a ramp, which is what you want. Flat `plane` parts, such as floor markings, get no hull; the report lists them. Something to stand on needs thickness.
- **Floors:** one part per storey, or slabs that touch exactly; `marmor lint` reports cracks as `GRAZING_GAP`.
- **Sills and steps:** at most 0.25 m, or the player stops there; many controllers climb 0.3 m by default. A container on a pallet base has a sill of 0.34 m: add a ramp, or say so when you hand it over.
- **Doors that open:** separate parts with a `joint` (core skill). Leave room for handle and trim, and put the hinge at the outer face of a deep frame.
- **A thing one can enter needs more texture than its outside asks for.** 2048 px on a hut of 4.4 m gave 100 px per m: fine from outside, soft from the first step inside.

**Replacing the furniture of a finished hall** (shelves, benches, boxes that are part of a baked model)

- Read the box of every old thing first and build the new one to that size, pivot on the floor in the middle. The layout is then a list of centre and turn, and nobody walks into something new.
- Take the old things out piece by piece: join points at the same place, find the loose shells, remove a shell only when its whole box lies inside the box of the thing. Cutting by single triangles bites into posts and floor. Do the same for every level and the collision shape.
- Check: triangles before, minus taken out, equals after; then rays down to the floor and out to the walls at every place.
- Keep the old hall in the scene, switched off, until somebody has walked and driven through the new one.

**Things a person uses or gets into** (a pod, a cockpit, a charging bay)

- **Measure what goes in before you draw the space.** A buggy of 2.53 m with its light bar would not have fitted under 2.4 m.
- **Test with the figure itself, not with its height:** lay it down, bend the back, close the lid in steps, take the smallest gap.
- Show a station with the thing it serves inside. An empty bay explains nothing.
- **What one can enter needs more texture than its outside asks for:** 2048 px on a hut of 4.4 m gave 100 px per metre, soft from 9 m on.

## 6. A Large Hall: Draw Calls and Levels

```marmor
units("m")
_conc = box(2.2, 2.2, 0.1) | cut(box(0.012, 3, 0.03), at=[(0,0,0.05)]) | cut(box(3, 0.012, 0.03), at=[(0,0,0.05)])
  | mat("concrete", color="#8F8C84", roughness=0.85) | paint("#7A766E", mask="noise", amount=0.5, scale=0.08, opacity=0.4)
_clad = box(1.2, 0.02, 1.2) | add(box(0.08, 0.06, 1.2), at=[(-0.5 + 0.25*i, -0.02, 0) for i in range(5)]) | bevel(sharp, 0.008, 1)
  | mat("clad", color="#7C8A91", metallic=0.3, roughness=0.5) | paint("#6D7C84", mask="noise", amount=0.5, scale=0.08, opacity=0.5)
_beam = box(1.1, 0.03, 0.3) | bevel(sharp, 0.012, 2) | smart_mat("painted_steel", color="#4A5157", wear=0.2, rust=0, dirt=0.3, scale=1.5)
_bar = box(1.1, 0.02, 0.18) | smart_mat("painted_steel", color="#C5682B", wear=0, rust=0, dirt=0.2, scale=1)
tile_sheet("concrete", "_conc", size=2, resolution=1024, samples=1)    # samples=1 only keeps this example quick
tile_sheet("clad", "_clad", size=1, resolution=512)
trim_sheet("steel", ["_beam", "_bar"], size=1, resolution=512)
floor = box(16, 24, 0.3, at=(0, 0, -0.15)) | uv_tile("concrete")
plinth_L = box(0.2, 24, 1.2, z0=0, at=(-8.1, 0, 0)) | uv_tile("concrete", tint="#E6E2DA")
plinth_R = box(0.2, 24, 1.2, z0=0, at=(8.1, 0, 0)) | uv_tile("concrete", tint="#E6E2DA")
wall_L = box(0.12, 24, 6.8, z0=1.2, at=(-8.1, 0, 0)) | uv_tile("clad")
wall_R = box(0.12, 24, 6.8, z0=1.2, at=(8.1, 0, 0)) | uv_tile("clad")
wall_end = box(16.4, 0.2, 8, z0=0, at=(0, 12.1, 0)) | uv_tile("clad")
roof = box(16.4, 24, 0.15, z0=8) | uv_tile("clad", scale=2, turn=90)
_post = box(0.04, 0.3, 8, z0=0) | add(box(0.04, 0.3, 8, z0=0), at=[(0.26, 0, 0)]) | add(box(0.24, 0.04, 8, z0=0) | move(0.13, 0, 0))
posts_L = _post | array(6, (0, 4, 0)) | move(-7.98, -10, 0) | uv_trim("steel", "beam")
posts_R = _post | array(6, (0, 4, 0)) | move(7.72, -10, 0) | uv_trim("steel", "beam")
def bar(p) = p | uv_trim("steel", "bar")
railing = tube([(5,-11.4,1.05), (5,11.4,1.05)], r=0.028, segs=8) | bar() | add(cyl(0.028, 1.05, segs=8, z0=0) | bar(), at=[(5, -11.4 + 1.9*i, 0) for i in range(13)], material_mode="transfer")
texel_density()
separate("posts_L")
separate("posts_R")
game_ready(target_tris=4000, texture_size=256, lods=[1.0], collision="convex_parts", name="hall")
hall_LOD1 = box(16.4, 24.2, 8.45, z0=-0.3, at=(0, 0.1, 0)) | cut(box(16, 24.2, 8, z0=0, at=(0, -0.1, 0))) | uv_tile("clad") | uv_tile("concrete", faces="z>-0.01 and z<0.01")
```
```text
query: texel density of 10 part(s): 512 px per m (from 256 to 512), looks sharp from 1.8 m away (1080p, 60 deg); lowest: roof 256, wall_end 512, ...
query: game_ready 'hall': 1084 -> 1084 tris, 4 draw call(s), ... textures 40.0 MB uncompressed, ...; shared sheets kept: clad, concrete, concrete_e6e2da, steel; ambient occlusion map on the second UV set: 2048x2048 px, 36 px per m, 38 pieces covering 85 %, shadows reach 2.5 m; LOD0 1084 tris, all on shared sheets
```

- **Reading the line:** `shared sheets kept` lists what stays on tiles and strips. Everything else is baked into the atlas; `all on shared sheets` means there is no atlas. The occlusion map holds the soft shadows of the whole hall (section 8). This hall has about 2,800 m² of surface: one 4096 px atlas would take 256 MB and reach 77 px per m at best.
- **Draw calls = materials.** `game_ready` merges the parts into one mesh per material; without it each part is its own draw call. An atlas adds one, every tint one.
- **Give a sheet only to what is large.** A small moving part (hook, fan, door handle, lift arm) needs its own draw call for every material it wears, so ten sheets on ten small parts add up fast. Paint those parts and let the atlas take them. On a real hangar that alone went from 59 to 43 draw calls, with no visible loss.
- **Split what is never seen at once.** A merged building is drawn whole even from inside one room. Call `game_ready(parts=[...], name="hall_east")` per room or bay. For many equal pieces use `inst` and export without `game_ready`: the `.glb` then stores each mesh once.
- **Levels:** set `lods=[1.0]` for buildings made of boxes and build the lower level by hand, as `hall_LOD1` above: shell only, same sheets, assigned after `game_ready`. A wall of 12 triangles has nothing to give: automatic levels keep such parts whole, so the level hardly gets lighter (1,084 to 800 triangles for this hall), and thin railings suffer first. The report's `silhouette match` is about LOD0 only. Automatic levels suit dense shapes: terrain, rocks, statues. A level made by hand has no occlusion map, so let it take over only from afar.

### What it changed on a real hangar

The same model (29 x 33 m outside, raised walkways, crane, 14 moving parts), first with everything in one 4096 px atlas, then with ten sheets and a 2048 px atlas for the props:

| | One atlas | Sheets |
|---|---|---|
| Walls and floors | 40 to 60 px per m | 512 px per m |
| Sharp in an eye picture of the hall, 1920 x 1080 | 0 % | 88 % |
| `.glb` | 95 MB | 83 MB |
| Textures in memory, uncompressed | 448 MB | 348 MB |
| Shadows in corners and at contacts | in the atlas | in one 2048 px map on the second UV set, 12 px per m |
| Draw calls | 19 | 43 |

The draw calls are the price. What else made it look right:
- **Shallow recesses need their own colour.** At 12 px per m the occlusion map does not see a door panel sunk 4 cm. Lay a thin plate in a darker sheet into the recess.
- **Rust streaks and drips** below bolts and vents: thin plates 3 mm in front of the wall, not touching it. They break up the repeat too, because they stand where the bolts are and not where the tile repeats.
- **Corners and contacts** get their depth from the occlusion map: see section 8.

## 7. Terrain and Streets

A road is a floor, a kerb is a strip 0.15 m high. For uneven ground, `uv_tile` alone leaves breaks between the cells: let it assign the material, then project from above with the sheet's `size`. Cliffs steeper than 45 degrees smear that way, so make them separate parts with plain `uv_tile`. A convex hull fills the valleys, so export with `collision="none"` and use `land_LOD0` as mesh collider in the engine.
```text
land = grid(16, 24, nx=32, ny=48) | set_position(offset="(0, 0, 0.5*noise(x*0.3, y*0.3, 0))") | thicken(0.4) | uv_tile("grass") | uv_project(projectors=[((0,0,1), (0,0,0))], size=2)
game_ready(parts=["land"], name="land", target_tris=6200, lods=[1.0, 0.25], collision="none")
```

## 8. Light and Shadow

- An emissive lamp glows but lights nothing. The engine needs a real light at each lamp: tell the user where they are.

**Shadows come in three layers, each for its own size.** A texture that repeats cannot know where the corners are, and a big model without corner shadows looks like cardboard.

| Layer | Holds | Who makes it |
|---|---|---|
| The sheet | Joints, bolts, grooves: millimetres to centimetres | You, by modelling them into the sample |
| Occlusion map, one for the whole model on the second UV set | Corners, under walkways, behind pipes, crates on the floor: decimetres to metres | `game_ready`, by itself, when parts wear sheets |
| The engine | Tiny contacts and everything that moves (screen-space ambient occlusion); real light and shadow | Tell the user to switch it on |

The occlusion map is small because these shadows are soft: 12 to 36 px per m is enough where the colour needs 512. Its place is glTF's occlusion slot on UV set 2 (`texCoord: 1`).
- **`ao_distance`** is how far a surface shades, by default a fifth of the model and at most 2.5 m. 1 to 1.5 for a small room, 2 to 2.5 for a hall. More only greys everything.
- **`ao_map_size`**: 2048 at most by default. 1024 is enough for one room; take 4096 when the report says less than about 8 px per m. **`ao_strength=0.7`** when the engine adds its own on top and corners turn black.
- **Doors, cranes and lifts** shade only themselves, or their shadow would stay behind when they move.
- **`ao_map=false`** for kit pieces, and in the npm version while you are still trying things: there the map takes many times longer than in the native program.
- **Who shows it:** programs that read glTF as written (checked in three.js). A material you build in the engine often reads occlusion with the first UV set only, which looks like random stains: sample UV set 2 there, or leave the map out. Blender ignores it in renders.
- **Baked light in the engine** can use the same second UV set, since nothing overlaps on it. Without `game_ready`, make one yourself: end each part with `| uv_map("lightmap") | unwrap(margin=0.02) | uv_overlap() | uv_map("UVMap")`.

## 9. Check It Like a Player

```text
marmor render --scene --eye 1.2,1,1.65 --look -0.4,6,1.35 --fov 60 --size 1920x1080 --out eye.png room.marmor     # add --mode blur
marmor render --scene --view iso+density=512 --size 1000 --out density.png room.marmor
marmor lint room.marmor                                                    # with the game_ready lines taken out
```

| Check | Good |
|---|---|
| `texel_density()` before `game_ready`; it names the lowest parts | 512 where the player stands, nothing low within reach |
| Eye picture in every room, every doorway and 1 m from a wall | You cannot point at the repeat |
| `--mode blur` at the real screen size | Green. The room above is 88 % sharp; orange on a wall closer than 1.8 m is normal at 512, red is not |
| `iso+density=512` | Green. Orange is half, red a quarter or less, blue twice as much as needed |
| `iso+wire`, `front+tris` | No fans of thin triangles on flat walls |
| `marmor lint` | No `Z_FIGHT`, no `GRAZING_GAP`. `EXTREME_ASPECT` and `THIN_WALL` are normal on long building parts |

## 10. Costly Mistakes

| You see | Cause | Fix |
|---|---|---|
| Whole building blurry up close | One atlas for everything | Tiles and strips; atlas only for small things |
| One wall blurry among sharp ones | Paint or lettering on a part with a sheet | Lettering on its own plate |
| A line or a jump at every repeat | Bottom dirt, or an angled pattern that does not fit | `dirt(0.3, bottom=0)`; `scale = size * cos(angle) / n` |
| Bolts of different size side by side | Strip stretched to a higher face | Rows as high as the strip |
| Pattern breaks between pieces | Grid is no multiple of `size`, or `uv_tile` before `move` | 4 m grid with 1, 2 or 4 m tiles; place first, map last |
| Player stuck in an open doorway | One hull over the hole | Three boxes round the opening |
| Pieces missing from the layout | Two `inst` with the same `name=`: the second replaces the first | Name each differently |
| Floor or wall flickers | Two faces in one plane | Let them touch edge to edge, or move one 1 cm |
| Door panels and shallow recesses look flat | Too fine for the occlusion map | A thin plate in a darker sheet inside the recess |
| Corners look flat, like cardboard | `ao_map=false`, a level made by hand, or a viewer that ignores UV set 2 | Section 8 |
| Random dark stains all over | Occlusion map read with the first UV set | Sample UV set 2 in that material |
| Railings like sails from afar | Too few triangles left for thin bars | `lods=[1.0]` and a hand-made `_LOD1` without the railings |

Mesh quality of props: `marmor-topology`. Unwraps, labels and customer textures: `marmor-uv`.
