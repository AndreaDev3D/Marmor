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
| `target_tris` | Everything together, moving parts included. A model below it keeps its own mesh, so set it a little above your count if the first level must stay exactly as built. Do that for hero assets: taking 17 % off a finished motorbike pushed nine pairs of parts into each other |
| `lods` | Shares of that. Parts that would lose their shape keep more, so the last level can end above its share. If it still falls apart, raise it to 0.25 or 0.3 |
| `collision` | `"convex"` one hull: props, vehicles. `"convex_parts"` a hull per part: anything with an opening. `"box"`: walls and crates. `"none"`: you make your own |
| `cage` | How far to look for paint. 0.004 (metres) when panels, lettering or a cabin lie close behind each other, or colours bleed through |
| `ao_distance` | 0.25 for a car, or its cabin turns black |
| `ao_pose` | For whatever opens: `"open:0.5"` (the clip `open` at 0.5 s) or `"jawOpen"` (a shape key). Shade measured shut leaves door frames and mouths black. `remove_hidden` then also keeps what shows only when open. For limbs a list, `["rest", "bend:1"]`: shade stays only where every pose is dark |
| `ao_map`, `ao_map_size` | Only for models with repeating sheets: one small shadow map for the whole model on the second UV set, on by default. `false` for kit pieces. See `marmor-environments`, section 8 |
| `focus`, `focus_scale` | Screens, dials, labels, eyes: up to 16 times the pixels. `*` stands for any text: `focus=["gauge_*"]` |
| `attr("detail", expr=)` on a part, before `game_ready` | Triangles stay that many times smaller at a place inside one part: beak, face, hands (2 to 3 is plenty) |
| `focus_tris` | The same parts get up to 16 times more triangles than their size asks for: round eyes on a big animal |
| `near_only=["thorns"]`, `near_levels=1` | Hundreds of thorns, screws or berries stay out of the far levels: they cannot be simplified, and the log would show a LOD2 far above its share |
| `remove_hidden=true` | Drops whole parts that cannot be seen from outside, not single faces. Not for models that open |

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
5. **What rides along** (glass, handles, mirrors, lamps that switch) gets `joint("door", "fixed")`. Without it, it stays behind in the body. Then add `join_fixed=true` to `game_ready`: what is fixed to a moving part becomes one mesh with it, on every level. A lift with 12 parts on its arms went from 14 draw calls to 2. Leave it out when the game must reach such a part by its name, to hide it, light it or stretch it.
6. **Leave room.** 0.3 mm or more round pins and drums on small objects, 5 to 10 mm round car panels. A slide needs a hollow as long as its travel.
7. **Parts that press in** need a pocket behind them; doors need the inside of the frame modelled, because it will be seen.
8. **Movements that meet are tested together:** steering at full lock and full bump, a crane at the corners of its travel. A crane is three nested `prismatic` joints: bridge, trolley, hook.
9. **What is stretched stays on its own:** the ropes of a crane are scaled when the hook goes down, so they are a part with the pivot at their upper end, not joined with the hook.
10. **Clips, if the game wants them:** `animate("open", "door", [(0, 0), (1.2, -100)])` puts the movement in the file, one line per moving part, and `--view iso@open` shows four moments of it, `--out open.gif` plays it. Timing, walk cycles, loops in each engine: the `marmor-animation` skill.
11. **Sliding doors:** leave room for handles, bolts and trim, not only for the panel, and check what the open leaf covers.

Copies: `mirror(x)` joins the copy to the original when it touches the centre plane. For a separate right-hand part use `scale(-1, 1, 1)`. `game_ready` refuses `inst` copies; use `array(..., union=false)` or real parts.

**A second tool of the same family** (axe after pickaxe): write a small program that takes the finished script and replaces only the part that differs. Handle, grips, sockets, scale and paint stay the same to the millimetre, and every hand pose fits.

**Changing a model that is already baked**

- **New part for an old model:** read sizes and material lines from the old script, build the part in its place on the whole model, and move the pivot only at the export. It fits at the first try.
- **Swapping a small part** (another fruit, handle, badge) needs no new bake: put the finished part with its own picture into the `.glb` in place of the old one, then look at the joint from close by.
- **Cutting a piece loose:** in every level, close the cut with a lid. To take things out, remove whole loose pieces whose box lies inside the thing. Removing single triangles bites into posts and floors.
- **"Nothing cuts through anything" does not see a piece that was forgotten** and hangs in the air. Look with the door open, from outside and inside.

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

## 5. Robots and Machines With Limbs

Build every joint as a machine would have it, not as two shells that meet: **a motor drum or tongue on one piece, a fork on the next, a pin through both.** It looks right from every side and turns without cutting into anything.

```marmor
units("cm")
tilt = 20
sx = 16
ex = sx + 26 * sin(rad(tilt))
ez = 140 - 26 * cos(rad(tilt))
def drum(r, w) = cyl(r, w, segs=32) | rotate(0, 90, 0)
def eye(r, l, t) = cyl(r, t, segs=32) | rotate(0, 90, 0) | add(box(t, 1.6 * r, l) | move(0, 0, -l / 2))
def hang(p, x, z) = p | rotate(0, -tilt, 0) | move(x, 0, z)
def link(l) = box(2.4, 2.4, l - 1.4) | move(0, 0, -(l + 1.4) / 2) | add(cyl(1.2, 2.4, segs=20) | rotate(0, 90, 0) | move(0, 0, -l))
  | cut(box(1.3, 6, 3.6) | move(0, 0, -l - 0.4)) | bevel(sharp, 0.12, 1) | add(eye(1.1, 2.2, 1.1)) | add(drum(0.6, 2.7) | move(0, 0, -l))
torso = box(24, 18, 40) | move(0, 0, 130) | bevel(all, 1.5, 2) | smart_mat("painted_steel", color="#DAD2C1", wear=0.1)
upper_arm_L = hang(box(9, 10, 16) | bevel(all, 0.8, 2) | move(0, 0, -11) | add(drum(4.6, 8)) | add(cyl(3.6, 12) | move(0, 0, -20)) | add(drum(4.6, 7) | move(0, 0, -26)), sx, 140) | smart_mat("painted_steel", color="#DAD2C1", wear=0.1)
forearm_L = hang(box(12, 10, 15) | bevel(all, 0.8, 2) | move(0, 0, -14) | add(eye(4.2, 9, 1.8), at=[(-4.7,0,0), (4.7,0,0)]) | add(drum(1.6, 13)) | add(eye(2, 0.1, 9) | move(0, 0, -23)) | add(box(9, 3, 3) | move(0, 0, -22)), ex, ez) | smart_mat("blackened_steel")
finger_L = hang(link(6) | move(0, 0, -25.2), ex, ez) | smart_mat("blackened_steel")
finger_tip_L = hang(link(5) | move(0, 0, -31.2), ex, ez) | smart_mat("blackened_steel")
upper_arm_R = upper_arm_L | scale(-1, 1, 1)
joint("upper_arm_L", "torso", "revolute", axis=(cos(rad(tilt)), 0, sin(rad(tilt))), limits=(-70, 40), pivot=(sx, 0, 140))
joint("forearm_L", "upper_arm_L", "revolute", axis=(cos(rad(tilt)), 0, sin(rad(tilt))), limits=(-70, 3), pivot=(ex, 0, ez))
joint("finger_L", "forearm_L", "revolute", axis=(cos(rad(tilt)), 0, sin(rad(tilt))), limits=(-70, 20), pivot=(ex + 25.2 * sin(rad(tilt)), 0, ez - 25.2 * cos(rad(tilt))))
joint("finger_tip_L", "finger_L", "revolute", axis=(cos(rad(tilt)), 0, sin(rad(tilt))), limits=(-70, 5), pivot=(ex + 31.2 * sin(rad(tilt)), 0, ez - 31.2 * cos(rad(tilt))))
joint("upper_arm_R", "torso", "revolute", axis=(cos(rad(tilt)), 0, -sin(rad(tilt))), limits=(-70, 40), pivot=(-sx, 0, 140))
game_ready(target_tris=8000, texture_size=1024, cage=0.25, ao_distance=14, name="robot")
```

- **Model each piece hanging from its joint at the origin,** then tilt and move it. The hinge axis tilts with it.
- **Mirror the other side** with `scale(-1, 1, 1)`. Its axis is `(x, -y, -z)` of the first side, and the same angles then give the same pose.
- **One motion per joint.** A shoulder is a turntable (swing), then a fork with a pin (raise); a neck that turns above the elbow (twist); a disc and a fork at the wrist (turn, bend). A finger is three links in slots of one knuckle block. A thumb swivels between two lugs, then has two hinges.
- **Layers along a shaft,** from the middle out: drum, 3 mm gap, fork, cap, bolt. Pieces that ride on the same shaft (knee cap, shoulder pad) get their own layer.
- **Gaps:** round the end of a link about its pin. The next link starts 3 to 5 mm outside that circle, so it can fold to 90°.
- **Armour** must stay clear of the neighbour's corner over the whole swing: cut the inside of the elbow back at a slant, the back of the knee likewise.
- **`cage=` and `ao_distance=` are in script units.** In centimetres 0.25 and 14 suit a person-sized robot.
- **Not the reference at any price.** Where a drawing shows a joint that cannot turn, build one that can and say so.
- **Test the unpainted build:** turn each joint through its range and look for parts that enter others. Also list what overlaps at rest: only pins in their holes may.
- **Cost:** each moving part is one draw call. Two full hands are 30 of them; for a crowd, give the fingers fewer links.
- **Jets and thrusters:** nozzle and fan are parts of their own (`revolute` about x and z). Write `socket("jet_L", at=..., facing="down", part="nozzle_L")` at the mouth of the nozzle: the engine hangs the flame there and it turns with the nozzle. Keep the legs out of the exhaust.

## 6. What Is in the File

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
- **Look at the collision shape before you hand it over.** `"convex_parts"` makes one hull for each connected shell: a drone got one block between its four legs and a wedge over its cargo bay. Make your own then: `collision="none"`, and after `game_ready(..., name="table")` one piece for each hull, `table_top_collision = box(30, 20, 8, z0=12) | group("table")`, `table_leg_FL_collision = convex_hull([...]) | group("table")`. A door carries its own: `door_collision = box(...) | joint("door", "fixed")`. One node for each piece, because Unity makes one convex collider from each mesh.

Write a `PIVOTS.md` next to the model whenever something moves: part, parent, motion, axis, range, pivot, all in the file's axes, and which parts the game has to drive itself.

### A Character With Bones

Parts with an `armature` keep it: every level gets the bones and weights, and all levels share one skeleton.

```text
crawler
  crawler_LOD0, _LOD1, _LOD2   skinned meshes, one draw call each
  crawler_armature             root > pelvis > spine > ...
  crawler_collision            hulls in the rest pose
```

- Animate the bones once; the level that is shown follows. `joint` is for machines, bones for what bends. One asset can have both.
- Every part must hold the same bones. A part without any follows the first bone, and the report names it.
- The collision shape does not follow the bones. Put capsules on the bones in the engine.
- Write a `RIG.md` instead of the `PIVOTS.md`. How to build the mesh: `marmor-organic`, section 7.

## 7. Into the Engine

`game_ready(engine="unreal")`, `"godot"`, `"unity"`, `"three"` or `"roblox"` names the collision shapes as that engine reads them, and leaves out the levels where the engine makes its own. Axes, test card, import scripts, what gets lost: `marmor-engines` skill.

| Engine | Model | Texture files, if wanted | Know |
|---|---|---|---|
| Unity | `.glb`, with the glTFast package; `.gltf` when the textures are large (`marmor-engines`, section 3) | `out/unity.textures`, `out/unity_hdrp.textures` | Tested. The importer mirrors x: the car's left is -X there, and the y and z parts of a rotation axis change sign. A joint that turns by `a` about the script's +X, +Y or +Z is `Quaternion.Euler(a,0,0)`, `(0,0,a)` or `(0,-a,0)` there; open one door and look before you trust it. Build the `LODGroup` from the `_LODn` names |
| Unreal | `.glb` | `out/unreal.textures` (green-down normals, ORM) | Check one steering and one door direction after import |
| Godot, three.js | `.glb` | `out/godot.textures`, `out/three.textures` | Same axes as the file |

`.glb` has the textures inside, so the folders are only for people who build their own materials. They need the native program, not the npm one.

## 8. Check Before You Hand It Over

1. **The report line:** triangles, draw calls, `silhouette match` 99 % or more, `WT=ok NM=0` for every part. `ERR` or `WT=BAD` on the finished asset means two surfaces share an edge; the file is written all the same without `--strict`.
2. **A picture at rest and one in action:** render `--view iso`, then `--view iso@show:1` of a clip with everything open and steered (`animate("show", ...)`, one line per joint; `del("show")` before the export).
3. **`--view iso+tris`** shows what the engine draws. Fans of needles across a big flat panel are normal; on a curved one they show in the highlights: `marmor-topology` skill.
4. **Look at the lowest level** by itself: add `low = car_LOD2` as the last line of a copy and render it without `--scene`, with `--no-strict` (levels are many shells that touch). It only has to hold up from afar.

| You see | Cause | Fix |
|---|---|---|
| The wheel wobbles | Pivot not at its centre | Same x, y, z in `move` and `pivot` |
| The door's edge cuts into the body | Pivot inside the panel | Move it outside the skin |
| A handle stays behind when the door opens | No joint | `joint("door", "fixed")` |
| A part cannot be moved in the engine | It had no joint and was merged | Add one and rebuild |
| One door costs five draw calls | Handle, hinges and lock are parts of their own on the door | Make them one part: `add(handle, material_mode="transfer")` on the door keeps every paint |
| A light ring or lamp strip falls to pieces from LOD1 on | It lies in a groove | Let it stand out by 1 mm |
| Black dots at poles and caps | Normals of length 0 | Count them in the exported file and give them the direction of their face |
| Two wheels at once after changing level | The old level is still visible | One `_LODn` everywhere |
| `game_ready` says islands do not fit | Thousands of tiny parts | `texture_size=2048`, also for drafts |
| Lint reports overlaps only after `game_ready` | The first level was reduced | `target_tris` above the model's own count |
| Fins behind a grille cost most of the texture | Every hidden strip gets its share | `focus` on what is seen, or fewer, deeper fins |
| A screen, label or lens is there in LOD0 and gone from LOD1 on | It lay in a pocket of 2 or 3 mm, and the simplifier closed the pocket above it | Lay it on the flat face on a dark bezel plate a little larger than itself, its top 0.5 mm above everything round it. Tried: readable in all four levels. A coarse level lifts a flat face by up to 1.5 mm: on a vehicle of 2.3 m with 21,000 triangles in LOD2 it took a glass slab standing 4.5 mm proud |
| Ribs of a hose, a ladder rung or a cable end up as random facets | They were shape: hundreds of tiny rings that the simplifier tears apart | A plain tube, the ribs as relief: `paint(height=, expr=)` with `sin(6.28*along(PATH)/1.7)`, where `PATH` has rows with a way in the units of the model |
| Steel rings round cloth turn into polygons and the cloth pokes through | Triangles are shared by area, and the cloth takes nearly all | `focus=["ring_*"], focus_tris=3`, and a budget that leaves the cloth its folds |
| Saw teeth where the light leaves a fold | The fold was a sharp crease on a coarse grid | Round the crease in the formula, `sqrt(sin(a)^2 + 0.03)` instead of `abs(sin(a))`, and make the source grid twice as fine; only the baked source gets heavier |
| Lowest level in shreds | Too few triangles for many small parts | `lods=[1.0, 0.5, 0.3]`, or no joint on tiny parts |
| The door is shut for the player | A hull closes the opening | `collision="convex_parts"`, frame as separate boxes |
