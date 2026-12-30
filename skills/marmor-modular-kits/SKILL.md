---
name: marmor-modular-kits
description: Modular building kits and level pieces that snap together, built with Marmor - grid and footprint, wall thickness, pivots, player and building sizes for doors, stairs, corridors and ceilings, corners, ends and inner corners, facade bays, stairwells, pipes, piece lists and names, shared textures, hiding repetition, vertex colour blending, collision, and the layout tests that prove a kit works. Use when the user asks for a modular kit, tileset, building set, wall and floor pieces, dungeon or corridor pieces, a facade, a level kit, greybox or blockout pieces, snap-together parts, a stairwell or a pipe set for Unreal, Unity or Godot.
---

# Modular Kits in Marmor

A kit is a set of rules first and a set of models second. Fix grid, wall, door and storey height before the first pretty piece: every later change moves hundreds of placed copies. One large building with its own textures: `marmor-environments`. This skill is about pieces that a level designer puts together in ways you did not plan.

## 1. Fix These Numbers First

| Decision | Good start | Why |
|---|---|---|
| Footprint | 4 x 4 m cell, or 3 to 4 m bay | Must be a whole multiple of the smaller sub-kits: a 4 m room meets a 2 m corridor, a 3 m room leaves a gap |
| Snap | half the footprint | The larger the snap, the faster and safer the building |
| Storey | 3 m, or 18 or 24 equal steps | Storey = steps x rise, otherwise the stair misses the floor |
| Floor thickness | 0.2 to 0.3 m, below z = 0 | Decided early, or two storeys share one plane and flicker |
| Wall thickness | 0.2 to 0.3 m, the same everywhere | Doors, windows and corners all depend on it |
| Door opening | one size for all kits, plus one double size | Any kit then joins any other |

The full bounds of a piece stay **inside** its footprint. Trim that sticks out over a neighbour's cell cuts into whatever stands there. Skyrim used 128 units for a character, 256 for a corridor cell and 512 for a room cell; Fallout 4 kept cubes about two characters high.

**Engine grids:** Godot's `GridMap` starts with 2 x 2 x 2 m cells and centres pieces in height; set your own cell size and switch *Center Y* off for pieces with the floor at 0. Unreal counts in centimetres, so 4 m is 400.

## 2. Sizes for a Player

| Thing | Building rules (US) | In a game |
|---|---|---|
| Door, clear | 0.815 x 2.03 m or more | 1.0 to 1.2 x 2.1 to 2.2 m |
| Corridor | 0.915 m; 1.12 m on escape routes | at least two characters wide: 1.5 to 2 m |
| Ceiling | 2.29 m on escape routes | 2.7 to 3 m; more for a camera behind the player |
| Step | rise 0.10 to 0.18, tread 0.28 m or more | the same: 0.167 / 0.28 fits a 3 m storey |
| Handrail; guard at an edge | 0.865 to 0.965 m; 1.07 m | the same |
| Ramp | 1 : 12, about 5 degrees | up to 30 degrees; Unreal and Godot stop at 45 |
| Highest single step | - | Unity: 0.1 to 0.4 m for a 2 m figure; Godot's navigation: 0.25 m |

Real doors and corridors feel cramped on a screen, so games widen them. Leave steps and rails at their real size: they are what the eye measures a room by.

## 3. Where the Wall Stands, Where the Pivot Sits

| System | Wall | Pivot | Take it for |
|---|---|---|---|
| **Room cells** | inside the cell | middle of the cell, floor height | Dungeons, bunkers, interiors. A piece turns in place and still fits. Two rooms side by side give a double wall, so nobody may see it from the end |
| **Lines and posts** | centred on the grid line | left end, floor height | Buildings seen from both sides; posts on the grid points hide the ends (`marmor-environments`, section 4) |
| **Facade bays** | front face on the line, thickness behind | left end of the front face | Streets; trim may stick out forwards, never sideways |

Never change a pivot after pieces have been placed. In Marmor the world origin is the pivot: build the piece there and do not use `pivot()`, which makes `game_ready` treat it as a moving part.

### A Room Kit and Its Layout

```marmor
units("m")
C = 4             # footprint: a square cell with the pivot in its middle, floor at z = 0
W = 0.25          # wall, always inside the cell
H = 3
def wall(x, y, sx, sy) = box(sx, sy, H, z0=0, at=(x, y, 0))
def paint_grey(p) = p | mat("wall", color="#B5AFA3", roughness=0.9) | mat("floor", color="#6F7579", roughness=0.8, faces="z<0.01") | mat("cut", color="#3A4046", faces="z>2.99")
_slab = box(C, C, 0.3, z0=-0.3)
_side = _slab | add(wall(0, C/2 - W/2, C, W)) | paint_grey()
_corner = _slab | add(wall(0, C/2 - W/2, C, W)) | add(wall(C/2 - W/2, 0, W, C)) | paint_grey()
_nook = _slab | add(wall(C/2 - W/2, C/2 - W/2, W, W)) | paint_grey()
_hall = _slab | add(wall(0, C/2 - W/2, C, W)) | add(wall(0, W/2 - C/2, C, W)) | paint_grey()
_door = _slab | add(wall(0, C/2 - W/2, C, W)) | cut(box(1.2, 1, 2.2, z0=0, at=(0, C/2, 0))) | paint_grey()
def turn(k) = (0, 0, 90*k)
inst(_corner, name="corner", at=[(8,4,0), (0,4,0), (0,0,0), (8,0,0), (8,16,0), (4,20,0), (0,20,0), (0,12,0), (8,12,0)],
  rot=[turn(0), turn(1), turn(2), turn(3), turn(0), turn(0), turn(1), turn(2), turn(3)])
inst(_side, name="side", at=[(4,0,0), (0,16,0)], rot=[turn(2), turn(1)])
inst(_door, name="door", at=[(4,4,0), (4,12,0)], rot=[turn(0), turn(2)])
inst(_hall, name="hall", at=[(4,8,0)], rot=[turn(1)])
inst(_nook, name="nook", at=[(4,16,0)], rot=[turn(0)])
```

- **Five pieces, 15 copies, two rooms and a passage.** A larger room also needs the plain slab for its middle. `_nook` is the piece everybody forgets: where the wall turns outwards, the diagonal cell has no wall of its own, and without this small post you look through the corner.
- Full list for one style: middle, side, corner, nook, door, window, passage, passage end, bend, T, crossing, stair, floor with a hole, and the same with a ceiling if it differs. A corridor set in Skyrim had 7 pieces, a cave set about 50.
- Leave the ceiling off in the layout or you see nothing.

## 4. Stairs That Meet the Floor

Rise = storey / steps, never the other way round. Two flights in a 4 x 4 m cell:

```marmor
units("m")
storey = 3
n = 9             # steps per flight, two flights per storey
r = storey/(2*n)  # rise 0.167
t = 0.28          # tread
y0 = -1.75        # first step; the piece fills a 4 x 4 m cell, pivot in the middle of the floor
def conc(p) = p | mat("concrete", color="#9A968D", roughness=0.9)
_steps = extrude2d([(min(floor(i/2), n - 1)*t, floor((i + 1)/2)*r*min(1, 2*n - 1 - i)) for i in range(2*n)], 0, 1.55) | rot(90, 0, 90)
_flight = _steps | cut(box(3, 6, 2) | move(0, 0, -1) | rot(atan(r/t)*180/pi, 0, 0) | move(0, 0.4, 0)) | conc()
flight_1 = _flight | move(-1.75, y0, 0)
flight_2 = _flight | rot(0, 0, 180) | move(1.75, y0 + (n - 1)*t, storey/2)
landing = box(3.5, 1.26, 0.2, z0=storey/2 - 0.2, at=(0, 1.12, 0)) | conc()
sill = box(3.5, 0.25, 0.2, z0=storey - 0.2, at=(0, -1.875, 0)) | conc()
walls = box(4, 4, storey, z0=0) | cut(box(3.5, 3.75, 9) | move(0, -0.125, 0)) | mat("plaster", color="#C4BBA8", roughness=0.9)
_post = cyl(0.015, 0.9, segs=8, z0=0)
rail = tube([(-0.26, y0 + 0.5*t, r + 0.9), (-0.26, y0 + 7.5*t, 8*r + 0.9), (0.26, y0 + 7.5*t, 10*r + 0.9), (0.26, y0 + 0.5*t, 17*r + 0.9)], r=0.025, segs=8)
  | add(_post, at=[(-0.26, y0 + (i + 0.5)*t, (i + 1)*r) for i in range(8)]) | add(_post, at=[(0.26, y0 + (i + 0.5)*t, (17 - i)*r) for i in range(8)])
  | mat("rail", color="#2F3A40", metallic=0.8, roughness=0.5)
```

- **The sill** is the edge of the next floor. Stacked, it carries the first step of the storey above; without it the flight ends in the air. The ground slab is not in the piece, because in the second storey it would close the shaft.
- Headroom is storey height minus slab, 2.8 m here. A single straight flight needs 17 x 0.28 = 4.8 m, more than one cell.
- Export each flight as its own part: the convex hull of a flight is a smooth ramp, which is what a player's capsule wants.

## 5. A Facade From Six Pieces

```marmor
units("m")
B = 3             # bay width; pivot at the left end of the wall's front face, floor of the storey at z = 0
def col(p, name, c) = p | mat(name, color=c, roughness=0.8)
def ax(p) = p | move(B/2, 0, 0)
def wall(h, w, z1, z2) = box(B, 0.3, h, z0=0) | move(0, 0.15, 0) | cut(box(w, 1, z2 - z1, z0=z1) | move(0, 0.2, 0))
def sash(w, h) = box(w + 0.04, 0.08, h + 0.04) | cut(box(w/2 - 0.09, 0.03, h - 0.12), at=[(-w/4, -0.03, 0), (w/4, -0.03, 0)]) | col("frame", "#E4DFD2") | mat("glass", color="#22303A", roughness=0.1, faces="y>-0.03 and y<-0.01 and front")
_dress = box(1.5, 0.22, 0.1, z0=0.8) | add(box(1.5, 0.16, 0.2, z0=2.7) | move(0, 0.03, 0)) | col("stone", "#8E877B")
_leaf = box(0.6, 0.06, 1.8, z0=0.9) | cut(box(0.46, 0.03, 0.06), at=[(0, -0.03, 1.05 + 0.14*i) for i in range(12)]) | col("shutter", "#4C6B5D")
_plain = wall(3.5, 1.2, 0.9, 2.7) | col("plaster", "#C9B79A") | add(sash(1.2, 1.8) | move(0, 0.2, 1.8), material_mode="transfer") | add(_dress, material_mode="transfer")
_window = _plain | ax()
_window_b = _plain | add(_leaf, at=[(-0.93, -0.02, 0), (0.93, -0.02, 0)], material_mode="transfer") | ax()
_shop = wall(4.5, 2.2, 0.6, 3.2) | col("stone", "#8E877B") | add(sash(2.2, 2.6) | move(0, 0.2, 1.9), material_mode="transfer") | add(box(2.6, 0.3, 0.6, z0=3.4) | col("sign", "#7A2E2A"), material_mode="transfer") | ax()
_door = wall(4.5, 1.2, 0, 2.9) | col("stone", "#8E877B") | add(box(1.24, 0.08, 2.94, z0=0) | cut(box(0.9, 0.03, 0.8, z0=0.2), at=[(0, -0.03, 0), (0, -0.03, 1), (0, -0.03, 1.9)]) | move(0, 0.2, 0) | col("shutter", "#4C6B5D"), material_mode="transfer") | ax()
_band = box(B, 0.42, 0.25, z0=0) | move(B/2, 0.09, 0) | col("stone", "#8E877B")
_cornice = box(B, 0.5, 0.2, z0=0) | add(box(B, 0.7, 0.2, z0=0.2) | move(0, -0.1, 0)) | add(box(B, 0.3, 0.7, z0=0.4) | move(0, 0.1, 0)) | move(B/2, 0.05, 0) | col("stone", "#8E877B")
inst(_shop, name="shop", at=[(0,0,0), (3,0,0), (9,0,0), (12,0,0)])
inst(_door, name="door", at=[(6,0,0)])
inst(_band, name="band", at=[(3*i, 0, 4.5) for i in range(5)])
inst(_window, name="window", at=[(0,0,4.75), (6,0,4.75), (12,0,4.75), (3,0,8.25), (9,0,8.25)])
inst(_window_b, name="window_b", at=[(3,0,4.75), (9,0,4.75), (0,0,8.25), (6,0,8.25), (12,0,8.25)])
inst(_cornice, name="cornice", at=[(3*i, 0, 11.75) for i in range(5)])
```

25 copies, 6 meshes. What makes it look built and not tiled:

- **A base, a middle, a top.** The ground floor is higher and of another material, the band and the cornice cast a shadow line and hide the joints between storeys.
- **Two versions of the window, shifted per floor.** One bay with a door breaks the row.
- **Depth:** glass 0.2 m behind the wall face, sills 0.1 m in front. Flat facades look like wallpaper.
- A corner needs a piece of its own, a pier as deep as the wall. Two bays that meet at 90 degrees leave a notch or run through each other.

## 6. Pipes, Rails, Cables: One Joint, One Ring

```marmor
units("m")
R = 0.1           # ends lie on a 0.5 m grid; every piece has a flange at its start and none at its end
def steel(p) = p | mat("pipe", color="#7D8A8F", metallic=0.7, roughness=0.45) | smooth(40)
def rod(path) = tube(path, r=R, segs=16) | add(cyl(0.15, 0.05, segs=24, z0=0) | bevel("top_rim or bottom_rim", 0.008, 1) | rot(0, 90, 0))
_run = rod([(0,0,0), (1,0,0)]) | steel()
_bend = rod([(0,0,0), (0.5,0,0), (0.5,0,0.5)] | fillet_path(0.25, segs=6)) | steel()
_tee = _run | add(tube([(0.5,0,0), (0.5,0,0.5)], r=R, segs=16)) | steel()
_cap = cyl(0.15, 0.07, segs=24, z0=0) | bevel(top_rim, 0.03, 3) | rot(0, 90, 0) | steel()
_valve = _run | add(box(0.3, 0.26, 0.26) | move(0.5, 0, 0) | bevel(all, 0.03, 2)) | add(cyl(0.025, 0.3, segs=12, z0=0) | move(0.5, 0, 0)) | steel()
  | add(torus(0.13, 0.02) | add(box(0.26, 0.03, 0.03)) | move(0.5, 0, 0.3) | mat("wheel", color="#B23A2A", roughness=0.5), material_mode="transfer")
inst(_run, name="run", at=[(0,0,0.5), (3,0,0.5), (4.5,0,1), (4,0,2.5)], rot=[(0,0,0), (0,0,0), (0,-90,0), (0,0,180)])
inst(_tee, name="tee", at=[(1,0,0.5)])
inst(_valve, name="valve", at=[(2,0,0.5)])
inst(_bend, name="bend", at=[(4,0,0.5), (4.5,0,2)], rot=[(0,0,0), (0,-90,0)])
inst(_cap, name="cap", at=[(1.5,0,1), (3,0,2.5)], rot=[(0,-90,0), (0,0,180)])
```

- **The ring belongs to the start of a piece only.** With one at each end, two rings lie in each other at every joint and flicker.
- Ends lie on the grid, also after a bend: bend radius plus straight part = 0.5 m.
- The same rule for rails (one post per piece), fences, cables, kerbs and gutters: half-open pieces plus one closing piece.

### Round kits: domes, tubes, round doors

- Draw the section with numbers first and let a script check every clearance. Three sizes on a sheet can look wrong together and still fit, once you know from where to where they are measured.
- **A flat window in a round tube:** lay the frame flat with points exactly where the bend will fall, then bend it: 432 triangles. Cutting a finished bevelled frame gave 3,700 and looked the same.
- **Small bolts** are six-sided cones with round normals: 6 triangles instead of 16. In rings of 24 that was a tenth of the kit.
- **Leave out faces that lie between two plates.** The frame of a dome went from 10,400 to 5,500 triangles, with nothing to be seen.
- **Turn a hinged door in steps and measure the smallest gap.** A flat leaf in a round wall ran 15 mm into its frame; no picture showed it.
- A way of width `w` through a circle of diameter `d` is only `sqrt(d*d - w*w)` high.
- **Walk the box twice:** through the visible model and through the collision shapes. Only the second found a bend whose collision was bent to the other side.

## 7. Textures, Blending, Repetition

One tile for walls, one for floors and one trim sheet dress a whole kit; how to make them is in `marmor-environments`, sections 1 to 3. For kits:

- **The footprint is a whole multiple of the tile's size** (1, 2 or 4 m on a 4 m cell), or the pattern jumps at every joint.
- `ao_map=false`: a piece does not know its future neighbours. The engine makes those shadows.
- Every piece on the same materials: engines draw equal meshes with equal materials together.

**Blend two textures by vertex colour.** The mesh carries a mask, the engine's material fades from clean to damp, mossy or broken. The mask needs vertices to live on: one every 0.5 m is a good start.

```marmor
units("m")
_brick = box(2.2, 0.1, 2.2) | smart_mat("brick", scale=1.3, dirt=0) | dirt(0.3, bottom=0)
tile_sheet("brick", "_brick", size=2, resolution=512)      # 2048 for the real one
wall = box(4, 0.2, 3, z0=0, at=(2, 0, 0)) | loop_cut((0, -0.1, 1.5), cuts=5) | loop_cut((2, -0.1, 0), cuts=7) | uv_tile("brick")      # a vertex every 0.5 m
game_ready(parts=["wall"], name="SM_Wall_4x3_A", lods=[1.0], collision="box", ao_map=false)
SM_Wall_4x3_A_LOD0 = SM_Wall_4x3_A_LOD0 | vcolor("blend", expr="(1, 1, 1, clamp(1.2 - z + 0.8*noise(1.5*x, 1.5*z, 3), 0, 1))")
```

- **Put the mask in alpha and leave red, green and blue at 1.** glTF multiplies `COLOR_0` into the base colour, so a mask in red turns the wall cyan or black in every viewer; alpha is ignored on opaque materials.
- `game_ready` drops colours, so set them on the `_LOD0` afterwards.
- In Unreal each placed copy can be painted by hand on top of that, but not on Nanite meshes. A reimport with another number of vertices loses the painted copies.

**Hide the repetition,** in the order players notice it: first repeated clutter and unique details, then stains, then the architecture. So the standard piece stays plain, and anything with a face (a poster, a crack, a broken tile) is a separate decal or prop.

- 2 or 3 versions of the piece that appears most, not of every piece. Same footprint, same openings, name ends in `_A`, `_B`.
- Cut long walls every 2 or 3 cells: a pier, a pipe run, a niche, a change of height.
- Turned or mirrored copies are free, except with lettering, and except when light and dirt have a direction.
- Build the plain pieces first and the showpieces last. A showpiece is seen once, a wall a thousand times.

## 8. Names and Collision

`SM_<Kit>_<Part>_<Size>_<Version>`: `SM_Bunker_Wall_4x3_A`, `SM_Bunker_WallDoor_4x3_A`, `SM_Bunker_StairU_4x4x3_A`. Kit first, so that a list sorts by kit; the size in metres; the version last. Say `Door`, not `D1`: the person who searches is not the one who built it.

- **Wall, floor, post:** `collision="box"`. **Doorway, window, arch:** build the wall as separate boxes round the opening and use `collision="convex_parts"`: one hull over a wall with a hole closes the hole.
- **Snap points** for a level tool or a generator are sockets: `socket("snap_E", at=(4, 0, 0), facing="right")` in the middle of each open end, facing out. Two pieces fit when two of them meet face to face. Lamps, signs and doors get theirs as well (`lamp`, `door_hinge`), so nobody measures by hand.
- Collision has the full wall thickness and ends exactly on the footprint. A gap of 1 cm between two hulls is enough to catch a foot or a wheel.
- Trim, pipes thinner than 0.2 m and rails near the wall get none.
- `engine="unreal"` or `"godot"` gives the hulls the names that engine reads; more in `marmor-engines`.

## 9. Prove It Before You Dress It

All in plain grey, with `inst`, before any texture:

1. **Lint the layout:** `marmor lint layout.marmor` must say `0 findings`. `Z_FIGHT` = two pieces in one plane, `GRAZING_GAP` = a slit that lets light through.
2. **The loop:** lay pieces in a circle back to the first. An error of 1 cm per piece shows up here.
3. **The stack:** the same layout again, one storey higher.
4. **Misuse:** a room of corridor pieces, a corner beside a corner, a door next to a stair. Somebody will.
5. **The walk:** sweep a box of 0.7 x 0.7 x 1.8 m through doors and along stairs with `clearance(_walk, part)`: `CLEAR`.
6. **The eye:** `marmor render --scene --eye X,Y,1.65 --look ...` in each room and at each inner corner.

A fault found here is fixed **in the piece**. A small filler that hides it stays in the kit for ever, and the next one follows.

| You see | Cause | Fix |
|---|---|---|
| Light through an inner corner | No `_nook` | Add it to the list |
| Flicker where two pieces meet | Both have the cap, ring or post | One side only |
| Rooms do not close after a loop | A piece longer than its footprint | `size=` in the report must be the footprint exactly |
| Stair ends 5 cm under the floor | Rise rounded to 0.17 | `storey/steps` as a formula |
| Player sticks in a doorway | One hull over the hole | Boxes round the opening |
| The wall is black or tinted in a viewer | Mask in red, green or blue | Mask in alpha |
| Pieces missing | Two `inst` with one `name=` | Each its own name |

**Limits in Marmor:** `game_ready` does not take scenes with `inst`: keep two scripts, one with the layout and one that exports the pieces. All pieces of one export lie on top of each other at the origin; that is right for the pivots, so judge the look in the layout.

## Before You Hand Over

- [ ] A table in the reply: piece, footprint, height, pivot, triangles, collision
- [ ] `size=` of every piece equals its footprint, floor at z = 0
- [ ] Layout with loop and stack: 0 findings; its picture is part of the delivery
- [ ] Storey / steps, door size and wall thickness written down for the next kit
- [ ] Texture count and draw calls per piece from the `game_ready` lines

## Sources

- [Burgess, Skyrim's Modular Approach to Level Design, GDC 2013](https://gamedeveloper.com/design/skyrim-s-modular-approach-to-level-design); [Fallout 4's Modular Level Design, GDC 2016](https://gdcvault.com/play/1023202/-Fallout-4-s-Modular)
- [ADA Standards: doors 404, stairs 504, handrails 505, ramps 405](https://www.access-board.gov/ada/); [Fire Code chapter 10: ceiling height, corridors, guards](https://www.seattle.gov/documents/Departments/Fire/Business/10_IFC_2021.pdf)
- [Unity Character Controller](https://docs.unity3d.com/Manual/class-CharacterController.html); [Unreal walkable slope](https://dev.epicgames.com/documentation/en-us/unreal-engine/walkable-slope-in-unreal-engine); Godot [CharacterBody3D](https://docs.godotengine.org/en/stable/classes/class_characterbody3d.html), [NavigationMesh](https://docs.godotengine.org/en/stable/classes/class_navigationmesh.html), [GridMap](https://docs.godotengine.org/en/stable/tutorials/3d/using_gridmaps.html)
- [Unreal static mesh pipeline: pivots, collision](https://dev.epicgames.com/documentation/en-us/unreal-engine/fbx-static-mesh-pipeline-in-unreal-engine), [mesh painting](https://dev.epicgames.com/documentation/en-us/unreal-engine/mesh-paint-tool-reference-in-unreal-engine); [glTF 2.0, COLOR_0 and alpha modes](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html)
