---
name: marmor-game-assets
description: Turns a Marmor model into an asset that works in Unity, Unreal, Godot or three.js - LODs, triangle and texture budgets, collision shapes, texture files per engine, and moving parts with correct pivots, such as wheels, suspension, steering, doors, bonnets, slides, triggers and cranes. Use when the user asks for a game-ready model, a drivable car, a door that opens, an animated machine or weapon, LODs, colliders, pivots, or import into an engine, or says a wheel wobbles, a door swings the wrong way, a part does not move or a model is too heavy.
---

# Game Assets and Moving Parts

`game_ready()` is the last statement of the script. It merges what stands still, keeps what moves on its pivot, bakes the paint, and adds levels of detail and a collision shape. Options: `marmor spec --topic baking`; joints: `--topic scene`.

Buildings follow other rules (repeating textures, collision per part, hand-made lower levels): `marmor-environments` skill.

## 1. Budgets

Ask what the asset is for. If nobody can say, these finished assets give a scale:

| Asset | Triangles, full level | Texture | Draw calls | `.glb` |
|---|---|---|---|---|
| Crate, barrel, sign | 300 to 2,000 | 512 to 1024 px | 1 | under 3 MB |
| Pistol, seen from close by | 20,900 | 4096 px | 9 | 50 MB; 17 MB at 2048 px |
| Radio with keys and doors, close by | 60,000 | 4096 px | 25 | 45 MB |
| Drivable car with cabin and engine bay | 150,000 to 200,000 | 4096 px | 50 | 75 MB |

A quarter of those triangles does for a car in traffic. Phones and the web want 1024 px and a tenth.

- **Textures decide the file size**, triangles hardly matter. Halving `texture_size` makes the file about three times smaller.
- **Every moving part and every see-through material costs one draw call at every level.** Give a joint only to what the game really moves.
- **Sharpness:** the report says `texture 112 px per m ..., looks sharp from 8.4 m`. If the player gets closer than that, raise `texture_size` or give the important parts `focus=`.

## 2. The Call

```text
game_ready(target_tris=20000, texture_size=2048, lods=[1.0, 0.45, 0.18], collision="convex", cage=0.004, name="radio")
```

| Argument | Choose |
|---|---|
| `target_tris` | Everything together, moving parts included. A model below it keeps its own mesh |
| `lods` | Shares of that. Parts that would lose their shape keep more, so the last level can end above its share. If it still falls apart, raise it to 0.25 or 0.3 |
| `collision` | `"convex"` one hull: props, vehicles. `"convex_parts"` a hull per part: anything with an opening. `"box"`: walls and crates. `"none"`: you make your own |
| `cage` | How far to look for paint. 0.004 (metres) when panels, lettering or a cabin lie close behind each other, or colours bleed through |
| `ao_distance` | 0.25 for a car, or its cabin turns black |
| `ao_map`, `ao_map_size` | Only for models with repeating sheets: one small shadow map for the whole model on the second UV set, on by default. `false` for kit pieces. See `marmor-environments`, section 8 |
| `focus`, `focus_scale` | Screens, dials and labels: up to 16 times the pixels |
| `remove_hidden=true` | Drops faces nothing can see. Not for parts that open |

While working use `texture_size=512` and one level, `lods=[1.0]`; run the full call at the end.

## 3. Moving Parts

Give a part a `joint` and it stays its own node with its origin on the pivot. Everything without one is merged.

```marmor
units("m")
def about(p, x, y, z, rx, ry, rz) = p | move(-x, -y, -z) | rot(rx, ry, rz) | move(x, y, z)     # turn a copy about a pivot
_shell = box(1.2, 0.5, 2, z0=0) | bevel(vertical, 0.02, 2)
frame = _shell | cut(box(1, 0.45, 1.8, z0=0.1) | move(0, -0.06, 0)) | smart_mat("painted_steel", color="#56636B", wear=0.2, rust=0.05, dirt=0.25)
door = box(0.98, 0.04, 1.78, z0=0.11) | move(0, -0.225, 0) | bevel(all, 0.006, 2)
  | smart_mat("painted_steel", color="#8C3B2E", wear=0.25, rust=0.05, dirt=0.25, seed=2)
  | joint("frame", "revolute", axis="z", limits=(-110, 0), pivot=(-0.5, -0.255, 0))
handle = box(0.03, 0.05, 0.2) | move(0.4, -0.26, 1) | bevel(all, 0.006, 2) | smart_mat("blackened_steel") | joint("door", "fixed")
_open10 = about(door, -0.5, -0.255, 0, 0, 0, -10)
_open110 = about(door, -0.5, -0.255, 0, 0, 0, -110)
clearance(door, frame)
clearance(_open10, frame)
clearance(_open110, frame)
game_ready(target_tris=1500, texture_size=512, name="locker")
```
```text
query: clearance(_open10, frame): CLEAR min_dist=0.0100 ...
```

Rules:
1. **One motion per joint.** A front wheel is three: suspension, steering, rolling.
2. **Model everything closed, straight and at rest.** Limits count from there: degrees for `revolute`, model units for `prismatic`.
3. **Pivot = the real hinge.** The middle of the axle for a wheel, the pin for a lever, the edge of the panel for a door, slightly outside the skin. A pivot inside a panel drives its edge into the frame. For a panel in a deep frame take the outer face of the frame.
4. **Test the direction and the whole way**, with `clearance` on turned copies as above: closed, just opened (5 to 10 degrees, where most hinges fail), half, fully open. `CLEAR` is good, `INTERSECTING` needs another pivot or more gap. `_` names stay out of the export.
5. **What rides along** (glass, handles, mirrors, lamps that switch) gets `joint("door", "fixed")`. Without it, it stays behind in the body.
6. **Leave room.** 0.3 mm or more round pins and drums on small objects, 5 to 10 mm round car panels. A slide needs a hollow as long as its travel.
7. **Parts that press in** need a pocket behind them; doors need the inside of the frame modelled, because it will be seen.
8. **Movements that meet are tested together:** steering at full lock and full bump, a crane at the corners of its travel. A crane is three nested `prismatic` joints: bridge, trolley, hook.
9. **Sliding doors:** leave room for handles, bolts and trim, not only for the panel, and check what the open leaf covers.

Copies: `mirror(x)` joins the copy to the original when it touches the centre plane. For a separate right-hand part use `scale(-1, 1, 1)`. `game_ready` refuses `inst` copies; use `array(..., union=false)` or real parts.

## 4. Vehicles

Metres, front facing **-Y**, up +Z, ground at z = 0, origin between the axles. The `.glb` then has +Z forward and +Y up, with the car's left at +X.

```marmor
units("m")
body = box(1.6, 3.8, 0.5) | move(0, 0, 0.6)
  | cut(cyl(0.40, 0.5) | rotate(0, 90, 0), at=[(0.8,-1.2,0.32), (-0.8,-1.2,0.32), (0.8,1.2,0.32), (-0.8,1.2,0.32)])
  | bevel(all, 0.02, 2) | smart_mat("painted_steel", color="#B5472A", wear=0.15)
def hub(x, y) = cyl(0.06, 0.08) | rotate(0, 90, 0) | move(x * 0.6, y, 0.32) | smart_mat("blackened_steel")
def tyre(x, y) = cyl(0.32, 0.2) | bevel(all, 0.03, 3) | rotate(0, 90, 0) | move(x * 0.75, y, 0.32) | smart_mat("rubber")
upright_FL = hub(1, -1.2) | joint("body", "prismatic", axis="z", limits=(-0.08, 0.06), pivot=(0.6, -1.2, 0.32))
knuckle_FL = box(0.04, 0.1, 0.1) | move(0.53, -1.2, 0.32) | smart_mat("blackened_steel")
  | joint("upright_FL", "revolute", axis="z", limits=(-35, 35), pivot=(0.6, -1.2, 0.32))
wheel_FL = tyre(1, -1.2) | joint("knuckle_FL", "revolute", axis="x", pivot=(0.75, -1.2, 0.32))
wheel_RL = tyre(1, 1.2) | joint("body", "revolute", axis="x", pivot=(0.75, 1.2, 0.32))
game_ready(target_tris=6000, texture_size=512, name="car")
```

- **Names:** `wheel_FL`, `knuckle_FL`, `upright_FL`, `door_L`, `hood`, `steering_wheel`, `pedal_brake`. Import scripts find parts by name, so keep one pattern.
- **Wheel:** the pivot at its exact centre, or it wobbles. The tyre's lowest point at z = 0.
- **Axes:** wheels turn about x, steering about z, doors about z, bonnet, boot and pedals about x. A steering wheel turns about its own tilted column: `axis=(0, 0.9, 0.42)`.
- **Suspension arms, dampers and tie rods** swing with the wheel. Give each a `revolute` joint at its inner mount. The engine's script must move them; tell the user.
- **Body panels:** build one skin and cut doors, bonnet and boot out of it, so all gaps are even. For a bonnet, hollow the body with the same sections pulled 3 cm inwards, `intersect` the skin with the panel's outline and `cut` a slightly larger outline from the body. Hinge on the **top** rear edge.
- **A body that comes off:** join the skin panels into one part with `add(..., material_mode="transfer")` and a `fixed` joint to the frame. Hang bonnet and lights on it.
- **Off-road tyres:** add tread blocks one ring at a time, with a gap between rings. Blocks that touch make the tyre non-manifold.
- **Check with the wheels turned:** full lock in both directions at full bump and full droop, against body and bumper.

## 5. What Is in the File

```text
car                      one root node
  car_LOD0, _LOD1, ...   everything that stands still
  car_collision          hull of the standing parts only
  wheel_FL               empty node on the pivot, carries extras.marmor_joint
    wheel_FL_LOD0, ...   the wheel's levels
  glass                  one level, always visible
```

- **Move `wheel_FL`, never `wheel_FL_LOD0`.**
- **To change level**, show every node ending in the same `_LODn` across the whole asset and hide the others.
- **Joint data** (`type`, `axis`, `limits`, parent) sits in `extras.marmor_joint`. No engine reads it by itself.
- **Collision** leaves moving parts out: wheels and doors need colliders in the engine. A convex hull also closes every opening.

Write a `PIVOTS.md` next to the model whenever something moves: part, parent, motion, axis, range, pivot, all in the file's axes, and which parts the game has to drive itself.

## 6. Into the Engine

| Engine | Model | Texture files, if wanted | Know |
|---|---|---|---|
| Unity | `.glb`, with the glTFast package | `out/unity.textures`, `out/unity_hdrp.textures` | Tested. The importer mirrors x: the car's left is -X there, and the y and z parts of a rotation axis change sign. Build the `LODGroup` from the `_LODn` names |
| Unreal | `.glb` | `out/unreal.textures` (green-down normals, ORM) | Check one steering and one door direction after import |
| Godot, three.js | `.glb` | `out/godot.textures`, `out/three.textures` | Same axes as the file |

`.glb` has the textures inside, so the folders are only for people who build their own materials. They need the native program, not the npm one.

## 7. Check Before You Hand It Over

1. **The report line:** triangles, draw calls, `silhouette match` 99 % or more, `WT=ok NM=0` for every part. `ERR` or `WT=BAD` on the finished asset means two surfaces share an edge; the file is written all the same without `--strict`.
2. **A picture at rest and one in action:** render `--view iso`, then a copy of the script with the parts turned by `about(...)` instead of `joint`, everything open and steered.
3. **`--view iso+tris`** shows what the engine draws. Fans of needles across a big flat panel are normal; on a curved one they show in the highlights: `marmor-topology` skill.
4. **Look at the lowest level** by itself: add `low = car_LOD2` as the last line of a copy and render it without `--scene`, with `--no-strict` (levels are many shells that touch). It only has to hold up from afar.

| You see | Cause | Fix |
|---|---|---|
| The wheel wobbles | Pivot not at its centre | Same x, y, z in `move` and `pivot` |
| The door's edge cuts into the body | Pivot inside the panel | Move it outside the skin |
| A handle stays behind when the door opens | No joint | `joint("door", "fixed")` |
| A part cannot be moved in the engine | It had no joint and was merged | Add one and rebuild |
| Two wheels at once after changing level | The old level is still visible | One `_LODn` everywhere |
| `game_ready` says islands do not fit | Thousands of tiny parts | `texture_size=2048`, also for drafts |
| Lowest level in shreds | Too few triangles for many small parts | `lods=[1.0, 0.5, 0.3]`, or no joint on tiny parts |
| The door is shut for the player | A hull closes the opening | `collision="convex_parts"`, frame as separate boxes |
