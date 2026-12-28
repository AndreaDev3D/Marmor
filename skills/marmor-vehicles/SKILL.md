---
name: marmor-vehicles
description: Cars, off-roaders, trucks, motorbikes, tanks and aircraft with real proportions and working parts - wheelbase, tyre and seat measurements, body and doors cut from one skin, glass, lights, interior, suspension and steering geometry, fork rake and trail, track loops, control surfaces, pivots and axes, damage, levels of detail and triangle budgets. Use when the user asks for a car, truck, jeep, van, motorbike, tank, tracked vehicle, plane, aircraft, wheel, rim, suspension, steering or cockpit, a drivable or destructible vehicle for Unity or Unreal, or says a car looks like a toy, wheels wobble or clip, or doors open wrong.
---

# Vehicles in Marmor

Part names, axes in the `.glb` and a first drivable rig are in `marmor-game-assets`; panel gaps and edges in `marmor-hard-surface`. Always: front is **-Y**, ground is z = 0, origin on the ground between the axles, the left side is +X.

## 1. Fix the Hard Points First

Order: ground, wheelbase, track width, tyres, clearance, seat and driver, steering wheel, engine. **The outline comes last.** Drawn first, it ends with wheels too small and a driver without legs: the toy look.

| Vehicle | Length x width x height (m) | Wheelbase | Clearance |
|---|---|---|---|
| Hatchback (VW Golf) | 4.28 x 1.79 x 1.48 | 2.62 | 0.13 |
| Off-roader (Defender 110) | 4.76 x 2.01 x 1.97 | 3.02 | 0.29 |
| Truck with trailer, EU limits | 16.50 x 2.55 x 4.00 | | |
| Motorbike (Yamaha MT-07), seat 0.81 high | 2.07 long | 1.40 | 0.14 |
| Tank (M1 hull), track 0.635 wide | 7.92 x 3.66 | 4.58 on the ground | 0.43 |
| Light aircraft (Cessna 172) | 8.21 x 11.00 span x 2.36 | | |

- **Tyre height** in mm = `2 * width * percent / 100 + inches * 25.4`: 205/55 R16 is 632, 315/80 R22.5 (truck) 1,075, 120/70 R17 (motorbike) 600.
- **Seat:** the hip is 127 to 405 mm above the heels in a car, 405 to 530 mm in a heavy truck. This number makes it feel like a sports car or a lorry.
- **Driver:** put a dummy of `tube`s (heel, knee, hip, shoulder, hand) and a head in the seat before you draw the roof. Keep it in the script as `_driver`.
- **Measure with the gear on.** Pack against the backrest, belly against the wheel, helmet against the tubes, boots on the pedals: on one buggy the pedals were 25 cm out of reach, and a figure with a backpack fitted no seat at all. A cut-out in the backrest or a place for the pack belongs into the first sketch.

## 2. One Skin, Cut Apart

**Side outline and front outline, extruded and intersected, give the body.** Write it as `solid(d)`, a macro that pulls every surface `d` inwards. `solid(0)` less `solid(0.04)` is the skin, a thin layer in between is the glass, and doors come out of the same skin, so every gap is even.

```marmor
units("m")
# 4.02 x 1.90 x 1.95 m, wheelbase 2.60, tyres 0.80. solid(d) is the whole body, d inside the paint
def side(p, x0, x1) = extrude2d(p, x0, x1) | rot(90, 0, 0) | rot(0, 0, 90)  # a (y, z) outline, along x
def front(p, l) = extrude2d(p, -l, l) | rot(90, 0, 0)  # an (x, z) outline, along y
def both(p) = p | join(p | scale(-1, 1, 1))
def solid(d) = side([(-2+d, 0.56+d), (-2+d, 1.12), (-1.95+d, 1.2-d), (-0.86+0.63*d, 1.24-d), (-0.54+0.63*d, 1.92-d), (1.94-d, 1.95-d), (2.02-d, 1.15), (2-d, 0.56+d)], -1.2, 1.2)
  | intersect(front([(-0.95+d, 0.5+d), (0.95-d, 0.5+d), (0.95-d, 1.2), (0.84-d, 1.98-d), (-0.84+d, 1.98-d), (-0.95+d, 1.2)], 3))
def doorway(g, x0, x1) = side([(-0.78-g, 0.62-g), (0.3+g, 0.62-g), (0.3+g, 1.84+g), (-0.5-g, 1.84+g), (-0.78-g, 1.3)], x0, x1)
def coat(p) = p | mat("paint", color="#7F8F6A", roughness=0.4)
def dark(p) = p | mat("trim", color="#26292B", roughness=0.7)
def steel(p) = p | mat("steel", color="#8D9498", metallic=0.8, roughness=0.4)
def clear(p) = p | mat("glass", color="#A9C4C8", alpha=0.3, roughness=0.05)
# one skin, 40 mm thick; every opening and every door comes out of it
_skin = solid(0) | bevel("sharp and z>0.7", 0.035, 3) | cut(solid(0.04)) | cut(cyl(0.46, 0.66, segs=36, axis=x, at=(0, 0, 0.4)), at=[(0.85, -1.3, 0), (-0.85, -1.3, 0), (0.85, 1.3, 0), (-0.85, 1.3, 0)])
_panes = front([(-0.74, 1.31), (0.74, 1.31), (0.68, 1.83), (-0.68, 1.83)], 0.6) | move(0, -0.9, 0) | join(side([(0.5, 1.3), (1.78, 1.3), (1.72, 1.78), (0.5, 1.78)], -1.2, 1.2))
_doorpane = side([(-0.67, 1.3), (0.21, 1.3), (0.21, 1.77), (-0.45, 1.77)], 0.5, 1.2)
_sheet = solid(0.015) | cut(solid(0.021))
_tubs = cyl(0.49, 0.44, segs=36, axis=x) | cut(cyl(0.46, 0.44, segs=36, axis=x, at=(0.04, 0, 0))) | cut(box(1, 1, 1, at=(0, 0, -0.33))) | array(2, (0, 2.6, 0), union=false) | move(0.7, -1.3, 0.4) | both()
_firewall = box(3, 0.03, 0.9, at=(0, -0.88, 0.9)) | intersect(solid(0.03))
body = _skin | cut(_panes) | cut(doorway(0.006, -1.3, 1.3)) | add(_tubs) | add(_firewall)
  | groove([[(-0.82, -1.9), (-0.82, -0.87), (0.82, -0.87), (0.82, -1.9)]], 0.008, 0.012, profile="square") | coat()
glass = _sheet | intersect(_panes) | clear() | joint("body", "fixed")
door_L = _skin | intersect(doorway(0, 0.6, 1.3)) | cut(_doorpane) | add(box(0.03, 0.16, 0.035, at=(0.955, 0.18, 1.1))) | coat() | joint("body", "revolute", axis="z", limits=(-70, 0), pivot=(0.952, -0.786, 1))
glass_door_L = _sheet | intersect(_doorpane) | clear() | joint("door_L", "fixed")
door_R = door_L | scale(-1, 1, 1) | joint("body", "revolute", axis="z", limits=(0, 70), pivot=(-0.952, -0.786, 1))
glass_door_R = glass_door_L | scale(-1, 1, 1) | joint("door_R", "fixed")
lamps = cyl(0.09, 0.03, segs=32, axis=y, at=(0.775, -2.015, 0.9)) | both() | mat("lamp", color="#E8EEF0", emissive="#FFF4D8", emissive_strength=0.4)
grille = box(1.24, 0.02, 0.02, at=(0, -2.01, 0.83)) | array(5, (0, 0, 0.035), union=false) | dark()
dash = box(1.6, 0.25, 0.24, at=(0, -0.74, 1.06)) | bevel(all, 0.03, 2) | add(tube([(0.38, -0.64, 1.018), (0.38, -0.4137, 1.1189)], r=0.025, segs=12)) | dark()
steering = torus(0.19, 0.014) | add(cyl(0.05, 0.03)) | add(box(0.37, 0.03, 0.015)) | rot(-66, 0, 0) | move(0.38, -0.4, 1.125) | dark() | joint("body", "revolute", axis=(0, 0.914, 0.407), pivot=(0.38, -0.4, 1.125))
seats = box(0.5, 0.5, 0.3, z0=0.6) | add(box(0.48, 0.13, 0.68, z0=0) | bevel(all, 0.03, 2) | rot(-14, 0, 0) | move(0, 0.24, 0.82)) | move(0.38, 0.08, 0) | both() | mat("cloth", color="#5A5148")
chassis = box(0.09, 4.06, 0.06, at=(0.42, 0.01, 0.53)) | both() | add(box(0.8, 0.08, 0.05, at=(0, -1.9, 0.53)) | array(4, (0, 1.25, 0), union=false)) | dark()
bumpers = box(1.86, 0.1, 0.17, at=(0, -2.07, 0.56)) | join(box(1.86, 0.1, 0.17, at=(0, 2.09, 0.56))) | bevel(all, 0.02, 2) | dark()
def axle(y0) = cyl(0.045, 1.7, segs=16, axis=x) | add(sphere(0.12, segs=16, at=(0.12, 0, 0))) | add(box(0.06, 0.12, 0.08, at=(0, 0, 0.06)), at=[(0.42, 0, 0), (-0.42, 0, 0)]) | move(0, y0, 0.4) | steel()
axle_F = axle(-1.3)
axle_R = axle(1.3)
_tyre = revolve([(0.21, -0.11), (0.35, -0.1275), (0.38, -0.12), (0.4, -0.09), (0.4, 0.09), (0.38, 0.12), (0.35, 0.1275), (0.21, 0.11), (0.21, -0.11)], segs=36) | mat("tyre", color="#1B1C1D", roughness=0.9)
_rim = revolve([(0, 0), (0.17, 0.02), (0.18, -0.1), (0.21, -0.1), (0.21, 0.1), (0.18, 0.1), (0.17, 0.05), (0.09, 0.05), (0.08, 0.09), (0, 0.09)], segs=36) | steel()
def wheel(s, y0) = _tyre | add(_rim, material_mode="transfer") | rot(0, 90*s, 0) | move(0.85*s, y0, 0.4)
wheel_FL = wheel(1, -1.3) | joint("axle_F", "revolute", axis="x", pivot=(0.85, -1.3, 0.4))
wheel_FR = wheel(-1, -1.3) | joint("axle_F", "revolute", axis="x", pivot=(-0.85, -1.3, 0.4))
wheel_RL = wheel(1, 1.3) | joint("axle_R", "revolute", axis="x", pivot=(0.85, 1.3, 0.4))
wheel_RR = wheel(-1, 1.3) | joint("axle_R", "revolute", axis="x", pivot=(-0.85, 1.3, 0.4))
# turned copies prove hinge line and arch: door just open, door fully open, inner front wheel at 38 degrees
def turned(p, x0, y0, a) = p | move(-x0, -y0, 0) | rot(0, 0, a) | move(x0, y0, 0)
_open5 = turned(door_L, 0.952, -0.786, -5)
_open70 = turned(door_L, 0.952, -0.786, -70)
_lock = turned(wheel_FL, 0.85, -1.3, 38)
clearance(_open5, body)
clearance(_open70, body)
clearance(_lock, body)
```

- **Hinge line** close to the **outer** skin at the door's front edge. A pivot in the middle of the sheet drives the door into the wing. Test at 5 degrees and fully open; they fail for different reasons.
- **Wheel arch:** a turned wheel needs `R * sin(angle) + W / 2 * cos(angle)` of room inwards from its centre, here 0.35 m. Forgetting it puts tyres into the body.
- **Two materials in one part:** `add(rim, material_mode="transfer")`. A plain `add` gives everything the first part's material.
- **`join` inside `add(...)`** can be refused on a hollow body. Build the pair in its own variable first, like `_tubs`.
- **Wheels** are seen close by and four times: about 36 sides for a 16 inch wheel. **Paint** needs real bevels; reflections break on edges that exist only in a normal map.

## 3. What Has to Be Separate

Everything that moves, breaks off, is see-through or lights up. One part, one motion:

| Part | Hangs on | Pivot | Moves |
|---|---|---|---|
| Wheel | Knuckle or solid axle | Its exact middle | About x |
| Knuckle | Suspension arm | Lower ball joint | About the leaning steering axis |
| Suspension arm | Chassis | Middle of its inner bushes | About y, with the wheel |
| Door; bonnet, boot | Body | On the hinge line | About z, 60 to 70 degrees; about x |
| Steering wheel | Body | Its middle | About its own column |
| Turret; gun | Hull; turret | Middle of the ring; the gun's bearing | About z; about x, +20 to -10 degrees (M1) |

**What the game hangs on it** gets a `socket`, on the part that carries it: `light_FL` on the lens facing front, `brake_L` facing back, `exhaust` in the mouth of the pipe facing back, `driver` at the hip point of the seat, `eyes` for the camera inside, `handle_L` on the **door**, `tow` at the coupling, `muzzle` on the gun. For four lamps it is one line: `[socket("light_" + n, at=(x, y, z), facing=f, part="body") for n, x, y, z, f in [...]]`.

**Saddles, bars and pegs:** `rider_seat` lies **on** the saddle, `hand_L` and `hand_R` in the middle of the grips, `foot_L` and `foot_R` on top of the pegs. Put a rider on before you hand it over (`marmor-weapons-props`, "Try it on the figure"): ours sat 10 cm above the saddle of a motocross bike, because the marker came from the drawing and not from the model. For the picture press the suspension by a third of its travel, front and rear by the same height. An unloaded bike under a rider looks like a toy.

**Steering angles** follow from the turning circle: outer wheel `asin(wheelbase / radius)`, inner wheel `atan(wheelbase / (sqrt(radius^2 - wheelbase^2) - track))`. The Golf (11.1 m circle) needs 28 and 38 degrees. Both wheels at one angle look wrong.

**Engines:** Unreal wants a root and at least four wheel joints, each exactly in the middle of its wheel. Unreal and Unity find the ground with a ray and move the wheel on a straight line; arms, dampers and rods follow only if a script turns them. Unity starts with a 0.5 m wheel radius and 0.3 m travel: enter the model's numbers.

## 4. Suspension

Model it if the camera sees behind the wheel or the wheel moves far. The balls sit **inside** the rim. The tie rod's inner end lies on the line between the arms' inner pivots, or the wheel steers when it bounces. Damper, rod and spring are three parts: the engine aims two at each other and squashes the third.

```marmor
units("mm")
# Right front corner. Wheel centre (-770, 0, 316), tyre 205/55 R16. The steering axis runs from the lower ball
# (-725, 0, 186) to the upper ball (-705, 8, 440): it leans in 4.5 degrees and back 1.8 degrees
def rod(a, b, r) = tube([a, b], r=r, segs=14)
def across(r, l, px, py, pz) = cyl(r, l, segs=24, axis=y, at=(px, py, pz))
def eye(p, b) = p | add(cyl(24, 22, segs=24, at=b)) | cut(cyl(15, 60, segs=24, at=b))
def steel(p) = p | mat("steel", color="#9AA0A5", metallic=0.7, roughness=0.4)
def dark(p) = p | mat("black", color="#4A5560", roughness=0.6)
def lug(px, py, pz) = across(8, 72, px, py, pz) | add(box(-px-315, 8, 40, at=((px-330)/2+5, py-26, pz)), at=[(0, 0, 0), (0, 52, 0)])
def arm(px, py, pz, b) = rod((px, -py, pz), b, 12) | add(rod((px, py, pz), b, 12)) | eye(b) | add(across(20, 40, px, -py, pz)) | add(across(20, 40, px, py, pz)) | cut(across(8.5, 600, px, 0, pz)) | steel()
def tilt(p) = p | rot(0, 7.1, 0) | move(-560, 0, 222)  # the line of the spring and damper
chassis = box(20, 340, 520, at=(-325, 0, 390)) | cut(box(60, 160, 320, at=(-325, 0, 370))) | add(lug(-390, -130, 205)) | add(lug(-390, 130, 205)) | add(lug(-450, -110, 425)) | add(lug(-450, 110, 425))
  | add(tilt(box(240, 120, 12, z0=420) | move(65, 0, 0))) | add(cyl(20, 86, segs=24, axis=x, at=(-373, 115, 296)) | cut(sphere(14.5, segs=24, at=(-416, 115, 296)))) | dark()
arm_lower = arm(-390, 130, 205, (-725, 0, 186)) | add(box(110, 130, 12, at=(-560, 0, 198))) | add(box(36, 8, 40, at=(-560, -26, 222)), at=[(0, 0, 0), (0, 52, 0)]) | add(across(8, 60, -560, 0, 222))
  | joint("chassis", "revolute", axis="y", limits=(-14, 14), pivot=(-390, 0, 205))
arm_upper = arm(-450, 110, 425, (-705, 8, 440)) | joint("chassis", "revolute", axis="y", limits=(-19, 19), pivot=(-450, 0, 425))
damper = tilt(cyl(22, 194, segs=24, z0=10) | add(cyl(50, 6, segs=32, z0=30)) | cut(cyl(10, 200, segs=20, z0=60)) | add(across(16, 42, 0, 0, 0)) | cut(across(8.5, 60, 0, 0, 0))) | dark() | joint("arm_lower", "revolute", axis="y", pivot=(-560, 0, 222))
damper_rod = tilt(cyl(9, 330, segs=20, z0=90) | add(cyl(50, 6, segs=32, z0=388))) | steel() | joint("chassis", "revolute", axis="y", pivot=(-508, 0, 639))
spring = tilt(tube(spiral_path(38, 38, turns=7, h=340.2, segs=20), r=6, segs=8) | move(0, 0, 41.9)) | mat("spring", color="#B8432F") | joint("damper", "fixed")
knuckle = tube([(-725, 0, 186), (-726, 0, 206), (-745, 0, 246), (-745, 0, 380), (-707, 7, 420), (-705, 8, 440)], r=[8, 9, 17, 17, 9, 8], segs=16) | add(cyl(46, 65, segs=32, axis=x, at=(-752.5, 0, 316)))
  | add(tube([(-745, 30, 300), (-722, 95, 272), (-715, 115, 274), (-715, 115, 300)], r=[11, 11, 9, 8], segs=14)) | add(sphere(14, segs=20), at=[(-725, 0, 186), (-705, 8, 440), (-715, 115, 300)])
  | steel() | joint("arm_lower", "revolute", axis=(0.079, 0.031, 0.996), limits=(-38, 38), pivot=(-725, 0, 186))
tie_rod = rod((-416, 115, 296), (-715, 115, 300), 8) | add(sphere(14, segs=20, at=(-416, 115, 296))) | eye((-715, 115, 300)) | steel() | joint("chassis", "prismatic", axis="x", limits=(-75, 75), pivot=(-416, 115, 296))
_tyre = revolve([(203, -88), (270, -102), (300, -98), (316, -80), (316, 80), (300, 98), (270, 102), (203, 88), (203, -88)], segs=36) | mat("tyre", color="#1B1C1D", roughness=0.9)
_rim = revolve([(0, 15), (150, 15), (150, 40), (60, 40), (60, 45), (180, 50), (190, -88), (203, -88), (203, 88), (190, 88), (186, 62), (60, 57), (0, 57)], segs=36) | steel()
wheel = _tyre | add(_rim, material_mode="transfer") | rot(0, -90, 0) | move(-770, 0, 316) | joint("knuckle", "revolute", axis="x", pivot=(-770, 0, 316))
# full lock about the leaning axis: 38 degrees as the inner wheel, 28 as the outer one
def lock(a) = wheel | move(725, 0, -186) | rot(0, -4.5, 0) | rot(1.8, 0, 0) | rot(0, 0, a) | rot(-1.8, 0, 0) | rot(0, 4.5, 0) | move(-725, 0, 186)
_inner = lock(-38)
_outer = lock(28)
clearance(_inner, arm_lower)
clearance(_outer, tie_rod)
```

## 5. Motorbikes

**Rake** is how far the steering axis leans back (24 to 25 degrees on a roadster), **trail** how far the tyre touches the ground behind that axis (about 90 mm). The axle then sits `R * sin(rake) - trail * cos(rake)` in front of the axis. Everything in front turns about the leaning axis; a fork that turns about z looks broken at full lock.

```marmor
units("mm")
# Front end of a roadster: tyre 120/70 R17, front axle at y = 0
R = 300
rake = 24.5
trail = 90
off = R * sin(rad(rake)) - trail * cos(rad(rake))  # the axle sits 42.5 in front of the steering axis
za = trail * sin(rad(rake)) + R * cos(rad(rake))  # and this far up along it
def steer(p) = p | rot(-rake, 0, 0) | move(0, -trail, 0) # build upright round the steering axis, then lean back
def pair(p) = p | add(p | scale(-1, 1, 1))
def steel(p) = p | mat("steel", color="#9AA0A5", metallic=0.8, roughness=0.35)
frame = steer(cyl(32, 140, segs=32, z0=818)) | add(pair(tube([(12, 285, 795), (95, 500, 775), (130, 760, 690)], r=24, segs=16))) | cut(steer(cyl(15, 300, segs=24, z0=700))) | mat("paint", color="#A33327", roughness=0.35)
fork = steer(pair(cyl(20, 510, segs=24, z0=480) | move(105, -off, 0) | add(box(150, 60, 24, z0=788) | move(55, -off/2, 0)) | add(box(150, 60, 20, z0=964) | move(55, -off/2, 0)) | add(box(26, 30, 90, z0=975) | move(60, 0, 0)))
  | add(cyl(14, 190, segs=24, z0=780)) | add(tube([(-370, 80, 1130), (-210, 20, 1140), (-110, 0, 1060), (110, 0, 1060), (210, 20, 1140), (370, 80, 1130)], r=11, segs=12))) | steel()
  | joint("frame", "revolute", axis=(0, 0.4147, 0.91), limits=(-35, 35), pivot=(0, 283, 819))
sliders = steer(pair(cyl(28, 330, segs=24, z0=290) | cut(cyl(20.5, 400, segs=24, z0=350)) | move(105, -off, 0)) | add(cyl(10, 220, segs=20, axis=x, at=(0, -off, za)))) | mat("black", color="#2A2C2F", roughness=0.6)
  | joint("fork", "prismatic", axis=(0, 0.4147, 0.91), limits=(0, 130), pivot=(0, 0, 300))
_tyre = revolve([(216, -43), (255, -60), (286, -50), (300, -19), (300, 19), (286, 50), (255, 60), (216, 43), (216, -43)], segs=40) | mat("tyre", color="#1B1C1D", roughness=0.9)
_rim = revolve([(11, -67), (150, -67), (150, -62), (45, -62), (40, -14), (195, -14), (200, -43), (216, -43), (216, 43), (200, 43), (195, 14), (40, 14), (45, 62), (150, 62), (150, 67), (11, 67), (11, -67)], segs=40)
  | cut(cyl(34, 300, segs=20), at=[(100*cos(2*pi*i/6), 100*sin(2*pi*i/6), 0) for i in range(6)]) | steel()
wheel_F = _tyre | add(_rim, material_mode="transfer") | rot(0, 90, 0) | move(0, 0, R) | joint("sliders", "revolute", axis="x", pivot=(0, 0, 300))
_up = wheel_F | move(0, 130 * sin(rad(rake)), 130 * cos(rad(rake)))  # full travel
clearance(_up, fork)
```

**The rear wheel** hangs on a swinging arm: `revolute`, axis x, pivot at its front bolt. Shock, rod and spring follow the arm at angles of their own. Compute those angles from the arm's angle with the law of the triangle, as here, instead of guessing keys; with guessed keys the rod leaves its eye halfway up.

```marmor
units("mm")
# Rear end: swingarm, shock with rod and spring, and a clip in which all four belong together. Wheel 640 high
def ay(d) = 240 * cos(rad(d)) - 70 * sin(rad(d))         # where the arm carries the shock's lower eye, arm raised by d degrees
def az(d) = 330 + 240 * sin(rad(d)) + 70 * cos(rad(d))
def long(d) = sqrt((ay(d) - 150) * (ay(d) - 150) + (720 - az(d)) * (720 - az(d)))      # upper eye to lower eye
def lean(d) = atan2(ay(d) - 150, 720 - az(d)) * 180 / pi
def hang(p) = p | rot(lean(0), 0, 0) | move(0, 150, 720)  # built hanging down from the upper eye, then leaned
def eye(r, w, y, z) = cyl(r, w, segs=24, axis=x, at=(0, y, z))
def steel(p) = p | mat("steel", color="#9AA0A5", metallic=0.8, roughness=0.35)
def black(p) = p | mat("black", color="#2A2C2F", roughness=0.6)
frame = tube([(0, -70, 200), (0, -70, 790), (0, 150, 800)], r=22, segs=16) | add(box(60, 90, 50, at=(0, -25, 330))) | add(eye(25, 60, 0, 330)) | add(box(8, 44, 90, at=(21, 150, 750))) | add(box(8, 44, 90, at=(-21, 150, 750)))
  | cut(eye(12.3, 200, 0, 330)) | add(eye(7.7, 50, 150, 720)) | black()
_side = tube([(60, 0, 330), (88, 240, 335), (95, 600, 320)], r=[26, 21, 16], segs=16)
swingarm = _side | add(_side | scale(-1, 1, 1)) | add(eye(12, 120, 0, 330)) | add(eye(18, 170, 225, 335)) | add(box(8, 44, 70, at=(24, 235, 375))) | add(box(8, 44, 70, at=(-24, 235, 375))) | add(eye(8, 56, 240, 400)) | add(eye(11, 220, 600, 320)) | steel()
  | joint("frame", "revolute", axis="x", limits=(0, 14), pivot=(0, 0, 330))
wheel_R = revolve([(12, -60), (60, -60), (60, -20), (230, -20), (240, -50), (280, -62), (320, -30), (320, 30), (280, 62), (240, 50), (230, 20), (60, 20), (60, 60), (12, 60), (12, -60)], segs=40) | rot(0, 90, 0) | move(0, 600, 320) | black()
  | joint("swingarm", "revolute", axis="x", pivot=(0, 600, 320))
shock = hang(cyl(22, 124, segs=24, z0=-174) | add(cyl(12, 60, segs=24, z0=-60)) | add(cyl(38, 6, segs=32, z0=-53)) | add(eye(16, 30, 0, 0)) | cut(cyl(10, 140, segs=20, z0=-190)) | cut(eye(8.2, 40, 0, 0))) | black()
  | joint("frame", "revolute", axis="x", pivot=(0, 150, 720))
shock_rod = hang(cyl(9, long(0) - 125, segs=20, z0=-long(0)) | add(cyl(38, 6, segs=32, z0=-long(0) + 32)) | add(eye(16, 30, 0, -long(0))) | cut(eye(8.2, 40, 0, -long(0)))) | steel()
  | joint("shock", "prismatic", axis=(0, -sin(rad(lean(0))), cos(rad(lean(0)))), limits=(0, 80), pivot=(0, 240, 400))
h = long(0) - 102                                        # the spring at rest; key "squeeze" at 1 = 80 mm shorter, its upper end stays
spring = tube(spiral_path(29, 29, turns=7, h=h, segs=20) | move(0, 0, -58.5 - h), r=4.5, segs=8) | shape_key("squeeze", offset="(0, 0, 80 / h * (-58.5 - z))") | hang() | mat("spring", color="#B8432F") | joint("shock", "fixed")
# one bump in 1 s: the arm leads, everything else is computed from its angle
def up(i) = 14 * sin(pi * i / 16) * sin(pi * i / 16)
animate("bump", "swingarm", [(i / 16, up(i)) for i in range(17)], ease="linear", loop=true)
animate("bump", "shock", [(i / 16, lean(up(i)) - lean(0)) for i in range(17)], ease="linear", loop=true)
animate("bump", "shock_rod", [(i / 16, long(0) - long(up(i))) for i in range(17)], ease="linear", loop=true)
animate("bump", "squeeze", shape=[(i / 16, (long(0) - long(up(i))) / 80) for i in range(17)], ease="linear", loop=true)
```

- **The spring is a shape key, not a scaled part:** scaling makes the wire flat. Its upper end stays, every other point moves up by its share.
- **With a rocker and pull rods** between arm and shock there is no short formula. Solve it in the script that writes the model (two circles meet in the pin), and write the solved keys into the clip.
- **A strut on a swinging arm:** let the script find the arm's angle at which the strut is shorter by the spring's stroke, and write arm, strut, rod and spring as five keys each. The strut's joint needs 0.05 degrees of slack at its limits; it first turns a hair the other way.
- **Look at the ends of the travel, not only at rest.** Bake the pose into a copy (`rot` and `move` about the pivots) and lint that. On a motocross bike rest was clean, and full travel showed a rod hitting its own bracket, a shock at the end of its bore and a tyre in the splash flap. The outer fork tubes must be bored through the clamps, or the sliders have nowhere to go.
- **The chain is one rigid part on the swinging arm.** At full travel it cuts a few millimetres into the front sprocket; say so. Link plates stay a little wider than the sprocket's teeth. Four turns of the front sprocket per turn of the wheel is close to real, and only whole turns loop.
- **Steering is one part:** bars, clamps, fork tubes, fender, number plate, lamp. Weld it from finished pieces with `add(piece, material_mode="transfer")`, so each keeps its paint; levers and throttle stay separate.
- **A side stand is a part with a joint,** and its length sets the lean at rest: 11 degrees on flat ground. Without one the parked bike stands upright by magic.
- **Knobby tyre:** 36 blocks per ring, three rings, with a gap between the rings. Off-road, 86,000 triangles with spokes and chain links; the two wheels and the chain are 40 % of them.

## 6. Tracks

A track is a closed chain of stiff links. A ribbon bent round the wheels stretches, and shoes at guessed steps never meet. Choose the pitch, the sprocket's teeth and the links in each run, then solve one free value (here the ramp's angle) until the chain closes.

```marmor
units("mm")
# One track of a 60 t tank: pitch 194, 78 shoes, 635 wide, 7 road wheels. The loop is a closed chain of straight links:
# 24 on the ground, 6 up each ramp, 4 round each end, 34 on top.
p = 194
d = 360 / 11  # one tooth of an 11-tooth sprocket
a = 21.2003  # ramp angle, solved so that the chain closes
f = (180 - a - 3 * d) / 2 + a  # direction of the first link on the sprocket
R = p / 2 / sin(rad(d / 2))  # the pins run on this radius
Rm = R * cos(rad(d / 2))  # and the middles of the links on this one
yc = 12 * p + 6 * p * cos(rad(a)) + R * cos(rad(f + 90 - d / 2))  # centre of the sprocket
zc = 25 + 6 * p * sin(rad(a)) + R * sin(rad(f + 90 - d / 2))
zt = zc + R * sin(rad(f + 3.5 * d - 90))  # height of the top run
def green(q) = q | mat("paint", color="#5E6650")
# one shoe between two pins at y = -97 and +97; it owns the pin at +97. Guide horn on the inside
_shoe = box(560, 169, 40, at=(0, 5.5, -5)) | add(cyl(11, 640, segs=12, axis=x, at=(0, 97, 0))) | add(box(26, 86, 48), at=[(306, 97, 0), (-306, 97, 0)])
  | add(box(44, 90, 90, z0=10) | transform("top", scale=(0.5, 0.5, 1))) | mat("steel", color="#7D8185", metallic=0.7)
ground = inst(_shoe, at=[(0, (i - 11.5) * p, 25) for i in range(24)])
top_run = inst(_shoe, at=[(0, (i - 16.5) * p, zt) for i in range(34)], rot=[(180, 0, 0) for i in range(34)])
def ramp(s) = inst(_shoe, at=[(0, s * (12 + (i + 0.5) * cos(rad(a))) * p, 25 + (i + 0.5) * p * sin(rad(a))) for i in range(6)], rot=[(s * a, 0, 0) for i in range(6)])
def bend(s) = inst(_shoe, at=[(0, s * (yc + Rm * cos(rad(f - 90 + i * d))), zc + Rm * sin(rad(f - 90 + i * d))) for i in range(4)], rot=[(s * (f + i * d), 0, 0) for i in range(4)])
ramp_R = ramp(1)
ramp_F = ramp(-1)
bend_R = bend(1)
bend_F = bend(-1)
# wheels come in pairs, the horns run between them; they roll on the inside of the shoes, 15 above the pins
def pairwheel(r, h) = revolve([(0, -200), (h, -200), (h, -125), (r-45, -125), (r-45, -190), (r, -190), (r, -45), (h, -45), (h, 45), (r, 45), (r, 190), (r-45, 190), (r-45, 125), (h, 125), (h, 200), (0, 200)], segs=36) | rot(0, 90, 0) | green()
_road = pairwheel(317.5, 85)
_arm = tube([(-245, 0, 0), (-245, -380, 130)], r=42, segs=16) | add(cyl(38, 60, segs=20, axis=x, at=(-230, 0, 0))) | add(cyl(50, 130, segs=24, axis=x, at=(-280, -380, 130))) | green()
road_wheel = inst(_road, at=[(0, (i - 3) * 755, 357.5) for i in range(7)], name="road_wheel")
road_arm = inst(_arm, at=[(0, (i - 3) * 755, 357.5) for i in range(7)], name="road_arm")
hull = box(30, 6400, 760, at=(-360, 0, 700)) | add(cyl(38, 150, axis=x, at=(-275, -yc, zc))) | add(cyl(80, 36, axis=x, at=(-337, yc, zc))) | add(cyl(25, 150, axis=x, at=(-275, -900, zt - 145)), at=[(0, 0, 0), (0, 1800, 0)]) | green()
rollers = pairwheel(130, 40) | join(pairwheel(130, 40) | move(0, 1800, 0)) | move(0, -900, zt - 145)
idler = pairwheel(Rm - 15, 85) | move(0, -yc, zc) | joint("hull", "revolute", axis="x", pivot=(0, -yc, zc))
_ring = cyl(296, 26, segs=44, axis=x) | add(box(26, 76, 80, z0=285) | transform("top", scale=(1, 0.5, 1)) | radial(11, axis=x))
sprocket = _ring | move(306, 0, 0) | add(_ring | move(-306, 0, 0)) | add(cyl(190, 620, segs=32, axis=x)) | rot(f - 180, 0, 0) | move(0, yc, zc) | green() | joint("hull", "revolute", axis="x", pivot=(0, yc, zc))
```

Near level: one shoe as an instance, as here. Far levels: a flat band with a moving texture. Teeth go **between** the end connectors; look at the sprocket from the side.

## 7. Aircraft

Cut the moving surfaces out of the finished wing: `aileron = _wing | intersect(_zone)`, `wing = _wing | cut(_wider_zone)`. The joint's axis follows the surface's **front edge**, not x, on a swept wing. Travel on a Cessna 172 in degrees: flaps 30 down; ailerons 20 up, 15 down, always opposite; elevator 28 up, 23 down; rudder 16 each way. The propeller turns about y; at speed a see-through disc replaces it.

## 8. Glass, Lights, Inside, Damage

- **Glass:** a thin closed sheet, one part per pane that can break. It never shares a surface with the paint, or it flickers.
- **Lamps:** one glowing material per function (head, brake, indicator), or the game cannot switch them one by one.
- **Inside:** seen from outside, seats, dashboard and steering wheel in dark colours are enough. Driven from inside, spend the triangles on what the driver faces; bake seats and vents.
- **Damage:** a panel that comes off needs something behind it. Dents are a second shape (shape keys, `marmor-characters`) or a broken twin named `_damaged`. Marmor does not simulate a crash.

## 9. Budgets and Levels

A hero car of a racing game has about 500,000 triangles (Gran Turismo 7). An open-world game (GTA V, counted by its modders) has 60,000 to 120,000, then 20,000 to 30,000 from 15 m, 10,000 to 15,000 from 30 m, 5,000 to 10,000 from 60 m, 500 to 1,000 from 120 m. The 4x4 above has 9,700.

Far away, parts and see-through materials cost more than triangles: join body, doors and inside, bake one material, make the glass solid and dark. Keep the paint's normals; a jumping reflection shows the switch. Phones and VR: `marmor-performance`.

## 10. Before You Hand Over

- `size=` matches the real vehicle; the tyres' lowest point is z = 0; `wheel_*` pivots are the wheels' middles.
- The dummy fits: head under the roof, hands on the wheel, feet at the pedals.
- **Sweep every joint in numbers.** 322 moved copies (steering x lean x suspension) in one script took a minute and found 40 collisions that no picture showed. On a drone five of seven kinds of joint touched something half way, and one had the wrong sign.
- `clearance` is CLEAR for doors at 5 degrees and fully open, front wheels at both locks, every wheel at full travel.
- Lint shows no `PART_INTERSECTION` and no `Z_FIGHT`. "Disconnected shells" is right for a pair of lamps, wrong for a body.
- `--view right+rig` and `top+rig`: every axis goes through its hinge or hub, every lamp's arrow points out.
- Pictures from the front corner, the side (compare with a photo), below, and through a window.
- Tell the user which parts move, about which axis, and which need a script.

## Sources

- Sizes: [Golf](https://www.volkswagen.co.uk/en/new/golf/golf-dimensions.html), [Defender](https://www.landrover.co.uk/content/dam/lrdx/pdfs/uk/110_Standard_Specification.pdf), [EU 96/53/EC](https://www.legislation.gov.uk/eudr/1996/53/data.html), [MT-07](https://yamahamotorsports.com/models/mt-07/specs), [M1](https://afvdatabase.com/usa/m1abrams.html), [Cessna 172, EASA](https://www.easa.europa.eu/en/downloads/7423/en), [tyre code](https://en.wikipedia.org/wiki/Tire_code), [seats, SAE J3103](https://saemobilus.sae.org/content/J3103_201807)
- Engines: [Unreal](https://dev.epicgames.com/documentation/unreal-engine/vehicle-art-setup-in-unreal-engine), [Unity](https://docs.unity.com/en-us/engine/current/manual/physics-section/physics-overview/collision-section/collider-shapes/wheel-colliders/class-wheel-collider), [BeamNG](https://documentation.beamng.com/modding/vehicle/vehicle-art/modeling/)
- Budgets: [GTA V](https://www.modding-forum.com/guide/1-lod-models/), [Gran Turismo 7](https://www.gtplanet.net/forum/threads/gran-turismo-7s-car-models-use-500-000-polygons-each.404567), [Simplygon](https://developer.microsoft.com/en-us/games/articles/2025/12/level-of-detail-vehicle-models-simplygon/)
