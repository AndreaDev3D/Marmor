---
name: marmor-animation
description: Animation clips in Marmor for games and film - doors, machines, wheels and turrets on joints, walk cycles, idles, breathing and tails on bones, four-legged gaits with planted feet, jumps, aiming, tools and slides for a playable figure (Unity Humanoid), real timing (falls, pendulums, steps, size), anticipation, overshoot and overlap, clean loops, GIF films and turntables, and how each engine plays the clips. Use when a model has to move - "animate it", "make the door open", "a walk cycle", "an idle", "a turntable", "a GIF of it working" - or when an animation looks stiff, floaty or weightless, slides on its feet, or does not loop.
---

# Animation: Make It Move Like It Weighs Something

A clip is a name plus one line for each thing that moves. Lines with the same clip name play together.

| What moves | Write | Values |
|---|---|---|
| A part on its `joint`: door, wheel, piston, turret | `animate("open", "door", [(0, 0), (1.2, 100)])` | seconds, then degrees or distance, inside the joint's limits |
| A bone of an `armature`: arm, tail, chest | `animate("walk", "shin_L", turn=[(0, (0,0,0)), (0.5, (40,0,0))])`, also `move=`, `scale=` | seconds, then degrees about x, y, z of the model |
| A shape key: mouth, eyelid, a bulging muscle, a dent, a flag | `animate("talk", "jawOpen", shape=[(0, 0), (0.2, 0.6), (0.5, 0)])` | seconds, then how much of the shape, 0 to 1 |

- **Joints for hard things, bones for what bends, shapes for what changes its form.** A robot with separate parts needs no skeleton: joints are exact, cheap, and nothing can bend by accident.
- Whole clip: `loop=true`, `length=`. One line: `ease="smooth"` (default), `"linear"`, `"step"`.
- Details: `marmor spec --topic scene`. Clips go into `.glb`, USD and `.blend`, and `game_ready()` keeps them. Write them when the parts are final and **before** `game_ready()`, which keeps triangles where the clips bend the model.

**Look at it after every change.** Four moments in one picture find wrong poses. Only the film shows wrong timing. `+rig` draws the joint axes, bones and sockets into it: wrong pivots are easier seen than guessed.

```bash
marmor render door.marmor --scene --out poses.png --view iso@open --size 900
marmor render door.marmor --scene --out door.gif  --view iso@open --size 480
marmor render door.marmor --scene --out axes.png  --view iso+rig@open:0.6 --size 900
```

## 1. Work in This Order

1. **Decide what the clip is for.** In play, the player waits for it: short. In a film shot, the eye follows it: longer, one idea at a time.
2. **Extreme poses first**, few keys: closed and open; contact and passing. Look at the four moments. A pose that does not read as a silhouette will not read moving.
3. **Timing second.** Only move keys in time. Watch the film.
4. **Then the small things:** the pause before, the overshoot after, parts that start later than others.
5. **Then the checks** in section 9: limits, collisions, feet, loop.

## 2. How Long Things Take

Falling, swinging and rolling are not a matter of taste. The eye knows them, and wrong ones read as "floaty" or "toy".

| Movement | Formula (m, s) | Values |
|---|---|---|
| Fall from height h | `t = sqrt(2*h/9.81)` | 0.1 m: 0.14 s · 0.5 m: 0.32 · 1 m: 0.45 · 2 m: 0.64 · 5 m: 1.01 |
| Bounce | Each rebound reaches `e*e` of the last height, each flight lasts `e` times the last | e = 0.8 rubber ball, 0.5 wood, 0.3 heavy crate |
| Pendulum, chain, lamp of length L, there and back | `T = 2*pi*sqrt(L/9.81)` | 0.25 m: 1.0 s · 1 m: 2.0 · 2.25 m: 3.0 |
| Wheel without slip | `degrees = 360*distance/(2*pi*r)` | r = 0.33 m: 174 degrees per metre |
| The same creature k times as large | time times `sqrt(k)`, speed times `sqrt(k)` | 4 times as tall: every step takes twice as long |

- **Size is speed.** The surest way to make a giant look small is to let it move as fast as a person. The last row comes from equal Froude numbers (`v*v/(g*leg)`), under which animals of different size move alike; people change from walking to running near 0.5.
- **A fall is no `smooth`.** `smooth` slows down before the ground, and the thing seems to land on a cushion. Write the parabola as keys with `ease="linear"`:

```marmor
# A rubber ball drops from 1 m and bounces: every rebound keeps 0.8 of the speed.
units("m")
G = 9.81; E = 0.8; R = 0.11
T0 = sqrt(2/G)                                   # first fall, 1 m
V = [G*T0*E**(k + 1) for k in range(6)]          # speed after each contact
S = [T0 + sum([2*V[j]/G for j in range(k)]) for k in range(7)]
ground = box(1.2, 1.2, 0.04, at=(0, 0, -0.02)) | mat("ground", color="#B9B4AA", roughness=0.9)
ball = sphere(R, at=(0, 0, R)) | smooth() | mat("rubber", color="#C8452F", roughness=0.6)
  | joint("ground", "prismatic", axis="z", limits=(0, 1), pivot="center")
drop = [(T0*i/8, 1 - G*(T0*i/8)**2/2) for i in range(8)]
hops = [(S[k] + 2*V[k]/G*i/8, V[k]*(2*V[k]/G*i/8) - G*(2*V[k]/G*i/8)**2/2) for k in range(6) for i in range(8)]
animate("drop", "ball", drop + hops + [(S[6], 0)], ease="linear")
```

For everything that has a motor, a muscle or a hand behind it, start here and adjust by eye (rules of thumb, not measurements):

| Thing | Seconds |
|---|---|
| Button, trigger, switch | 0.05 to 0.1 in, 0.1 to 0.15 back |
| Magazine out, lid flipped open | 0.2 to 0.4 |
| Cabinet door, drawer, chest lid | 0.5 to 0.9 |
| House door | 0.9 to 1.3 |
| Vault or blast door | 2.5 to 5, with bolts and wheel before it |
| Turret, crane, gun barrel | constant speed; 0.2 to 0.5 to start and to stop |

At 24 pictures per second a key at picture n sits at `n/24`; games usually show 60.

## 3. Machines: What Drives What

Real mechanisms move **one after the other**: unlock, release, travel, stop. This sells a door more than any texture.

```marmor
# A safe door: the wheel turns, the bolts leave their keepers, the door pops, swings, overshoots and settles.
units("cm")
def tone(p, c) = p | mat(c, color=c, metallic=0.4, roughness=0.5)
def keeper(z) = box(3, 3.4, 6, at=(-39.6, -8.6, z)) | cut(box(4, 2, 4.4, at=(-39.6, -7.8, z)))
def bolt(z) = box(14, 1.6, 4, at=(-34, -7.8, z)) | bevel(all, 0.3, 2) | tone("#9AA0A5") | joint("door", "prismatic", axis="x", limits=(0, 8), pivot="center")
frame = box(90, 14, 190, z0=0) | cut(box(74, 30, 174, z0=8)) | add(keeper(140)) | add(keeper(50)) | tone("#3B4248")
door = box(73, 4, 173, at=(0, -5, 95)) | bevel(all, 0.6, 2) | tone("#A8472C") | joint("frame", "revolute", axis="z", limits=(0, 115), pivot=(36.5, -7, 95))
wheel = torus(9, 1) | add(cyl(0.9, 17, axis="x")) | add(cyl(0.9, 17, axis="y")) | add(cyl(2, 5, z0=-4)) | rotate(90, 0, 0) | move(-14, -11, 95) | tone("#C9CDD0")
  | joint("door", "revolute", axis="y", limits=(-200, 200), pivot=(-14, -11, 95))
bolt_a = bolt(140)
bolt_b = bolt(50)
animate("open", "wheel", [(0, 0), (0.08, -6), (0.7, 180)])
animate("open", "bolt_a", [(0.25, 0), (0.6, 8)])
animate("open", "bolt_b", [(0.3, 0), (0.65, 8)])
animate("open", "door", [(0.75, 0), (0.85, 3), (0.95, 3), (1.9, 104), (2.2, 99), (2.5, 100)])
animate("close", "door", [(0, 100), (0.9, 4), (1.0, 0)])
animate("close", "wheel", [(0, 180), (1.05, 180), (1.5, 0)])
animate("close", "bolt_a", [(0, 8), (1.1, 8), (1.4, 0)])
animate("close", "bolt_b", [(0, 8), (1.15, 8), (1.45, 0)])
```

What is in there:

- **Anticipation:** the wheel goes 6 degrees the wrong way for 0.08 s. A movement against the direction, 3 to 10 % of the way, announces the big one.
- **Overlap:** the bolts start while the wheel still turns, and not both at once: 0.05 s between twins stops the mechanical twin look.
- **A hold:** at 3 degrees the door rests 0.1 s. The seal lets go, then the weight starts to move.
- **Overshoot:** 104, back to 99, rest at 100. 2 to 5 % for heavy things, more for light and springy ones. `smooth` never passes a key by itself, so an overshoot must be written.
- **Closing is not opening backwards.** It speeds up, hits the stop hard, and the bolts come after.
- The limits must allow the overshoot: a joint that rests at 100 needs `limits=(0, 115)`.

More rules:

- **Follow the force.** Motor, gear, rod, lever. Gears: the driven one turns `z1/z2` as far, the other way. A crank: angle at constant speed (`linear`), piston position calculated from it with `cos` and `sqrt`, never two eased movements side by side.
- **Constant speed is for motors only:** fans, belts, radar, tracks. Give those `ease="linear"`, and a loop of full turns.
- **Heavy things start late and stop late.** Long start, no small shakes. Light things jerk and rattle.
- Suspension: wheels go up fast and come down slower; the body follows 0.1 to 0.2 s later with half the way.
- **Recoil:** back in 0.03 to 0.05 s, `linear`; forward in 4 to 6 times that, `smooth`.

## 4. Walking

One cycle is two steps. A person of 1.75 m at normal pace: **1.02 s for a cycle, 1.3 m/s, 1.35 m from left heel to left heel**; each foot stands for 60 % of it, and for about 20 % both do. Animators count 12 pictures a step at 24 per second, which is the same.

| Pose | At | Leg in front | Leg behind | Body |
|---|---|---|---|---|
| Contact | 0 % | Nearly straight, heel down, thigh 23 to 30 degrees forward | On its toes | Low |
| Down | 12 % | Knee gives 20 degrees, foot flat | Leaves the ground | Lowest |
| Passing | 25 to 30 % | Straight under the body | Swings past, knee at 50 to 60 degrees | Rises to its highest |
| Up | 40 % | Behind the body, heel lifts | In front, knee stretching | Starts to fall forward |

At 50 % the other leg does the same. Arms swing against the legs; shoulders turn against the hips.

```marmor
# A figure of 1.75 m walks at 1.3 m/s, facing -y. 16 keys per cycle, degrees; the left heel lands at 0.
H = 1.75
_hip   = [23, 28, 23, 16, 6, -3, -2, -4, -10, -3, -5, 2, 14, 26, 34, 33]
_knee  = [4, 22, 22, 19, 10, 4, 15, 23, 22, 39, 36, 43, 51, 52, 45, 29]
_ankle = [2, 2, -1, 3, 4, 6, 15, 20, 20, 0, -27, -9, 5, 9, 8, 5]
_drop  = [-34, -36, -23, -5, 9, 10, -2, -21]     # hips, mm up and down, twice per cycle
def swing(deg, sign, half) = [(1.02*i/16, (sign*deg[(i + 8*half) % 16], 0, 0)) for i in range(17)]
def at_(x, y, z) = (x*H, y*H, z*H)
def rig(p) = p | armature(weights="none", bones=[
    ("hips", at_(0,0,0.53), at_(0,0,0.6)), ("chest", at_(0,0,0.6), at_(0,0,0.82), "hips"),
    ("thigh_L", at_(0.055,0,0.53), at_(0.055,0,0.285), "hips"), ("shin_L", at_(0.055,0,0.285), at_(0.055,0,0.045), "thigh_L"), ("foot_L", at_(0.055,0,0.045), at_(0.055,-0.09,0.01), "shin_L"),
    ("thigh_R", at_(-0.055,0,0.53), at_(-0.055,0,0.285), "hips"), ("shin_R", at_(-0.055,0,0.285), at_(-0.055,0,0.045), "thigh_R"), ("foot_R", at_(-0.055,0,0.045), at_(-0.055,-0.09,0.01), "shin_R"),
    ("arm_L", at_(0.12,0,0.8), at_(0.13,0,0.62), "chest"), ("fore_L", at_(0.13,0,0.62), at_(0.13,-0.02,0.47), "arm_L"),
    ("arm_R", at_(-0.12,0,0.8), at_(-0.13,0,0.62), "chest"), ("fore_R", at_(-0.13,0,0.62), at_(-0.13,-0.02,0.47), "arm_R")])
def limb(a, b, r) = tube([a, b], r=r*H, segs=12, cap="round")
def side(s, n) = limb(at_(s*0.055,0,0.53), at_(s*0.055,0,0.285), 0.034) | vgroup("thigh"+n) | add(limb(at_(s*0.055,0,0.285), at_(s*0.055,0,0.045), 0.024) | vgroup("shin"+n))
  | add(box(0.05*H, 0.15*H, 0.03*H, at=at_(s*0.055,-0.045,0.015)) | bevel(all, 0.01*H, 2) | vgroup("foot"+n))
  | add(limb(at_(s*0.12,0,0.8), at_(s*0.13,0,0.62), 0.022) | vgroup("arm"+n)) | add(limb(at_(s*0.13,0,0.62), at_(s*0.13,-0.02,0.47), 0.018) | vgroup("fore"+n))
body = limb(at_(0,0,0.53), at_(0,0,0.56), 0.075) | vgroup("hips")
  | add(limb(at_(0,0,0.64), at_(0,0,0.77), 0.085) | add(limb(at_(-0.1,0,0.8), at_(0.1,0,0.8), 0.03)) | add(limb(at_(0,0,0.8), at_(0,0,0.9), 0.03)) | add(sphere(0.06*H, at=at_(0,0,0.93))) | vgroup("chest"))
  | add(side(1, "_L")) | add(side(-1, "_R")) | smooth(40) | rig()
[[animate("walk", bone+leg, turn=swing(deg, sign, half), ease="linear", loop=true) for bone, deg, sign in [("thigh", _hip, -1), ("shin", _knee, 1), ("foot", _ankle, -1)]] for leg, half in [("_L", 0), ("_R", 1)]]
animate("walk", "hips", move=[(1.02*i/16, (0, 0, 0.001*_drop[i % 8])) for i in range(17)], ease="linear")
[animate("walk", arm, turn=[(0, (s*20, 0, 0)), (0.51, (-s*20, 0, 0)), (1.02, (s*20, 0, 0))]) for arm, s in [("arm_L", 1), ("arm_R", -1)]]
animate("walk", "chest", turn=[(0, (0, 0, 5)), (0.51, (0, 0, -5)), (1.02, (0, 0, 5))])
```

- **Copy the tables, then change them.** The angles are fitted to human gait so that the standing foot slides less than 2 cm at 1.3 m/s.
- **Many keys want `linear`.** With 16 keys a cycle, `smooth` stops at every turning point and the foot slides half as much again (28 mm instead of 18).
- **The hips are the walk.** Without the up and down it is a puppet on a string. They are low at contact and high in the middle.
- **Character comes from few numbers:** more `_drop` and slower is heavy or tired; shorter steps and less arm is careful; chest leaning forward is hurried; elbows bent and arms wide is strong. Keep the length of the cycle fitting the step, or the feet slide.
- **Running** has no moment with both feet down, and one with none. Two steps in 0.5 to 0.7 s, body lowest in the middle of the stance, elbows at 90 degrees.

**In place or moving?** Games want the cycle in place and move the character themselves. Write the speed next to the clip, `speed = way of the standing foot / time it stands`: at any other speed the feet slide. For a film shot, add the way to the hips: `move=[(t, (0, -1.3*t, z))]`, several cycles, no loop.

## 5. Four Legs and Planted Feet

A foot on the ground must stand still. So do not guess angles: **say where the foot is and let two triangles give the angles** (two-bone inverse kinematics). It fits into six short functions:

```marmor
# A four-legged robot, 0.7 m at the shoulder, facing -y, trots at 1.07 m/s. The feet stand still on the floor.
A = 0.32; B = 0.32; HIP = 0.56; REACH = 0.16; LIFT = 0.1; T = 0.6; DUTY = 0.5; N = 20
def fwd(p) = REACH*(1 - 2*p/DUTY) if p < DUTY else -REACH*cos(pi*(p - DUTY)/(1 - DUTY))
def up(p) = 0 if p < DUTY else LIFT*sin(pi*(p - DUTY)/(1 - DUTY))
def far(p) = sqrt(fwd(p)**2 + (HIP - up(p))**2)
def hip(p) = -(atan2(fwd(p), HIP - up(p)) + acos((A*A + far(p)**2 - B*B)/(2*A*far(p))))*180/pi
def knee(p) = 180 - acos((A*A + B*B - far(p)**2)/(2*A*B))*180/pi
def keys(phase, bend) = [(T*i/N, hip((i/N + phase) % 1) if bend == 0 else knee((i/N + phase) % 1)) for i in range(N + 1)]
def grey(p) = p | mat("grey", color="#5A6168", metallic=0.5, roughness=0.45)
def red(p) = p | mat("red", color="#C2452D", roughness=0.4)
def bore(p, x, y, z) = p | cut(cyl(0.024, 0.2, axis="x", at=(x, y, z)))
def upper(x, y) = tube([(x, y, 0.64), (x, y, 0.64 - A)], r=0.045, segs=16, cap="round") | bore(x, y, 0.64) | bore(x, y, 0.64 - A) | grey() | joint("body", "revolute", axis="x", limits=(-120, 60), pivot=(x, y, 0.64))
def lower(x, y) = tube([(1.45*x, y, 0.64 - A), (1.45*x, y, 0.03)], r=0.03, segs=16, cap="round") | add(cyl(0.02, 0.136, axis="x", at=(1.094*x, y, 0.64 - A))) | red()
body = box(0.26, 0.86, 0.2, at=(0, 0, 0.68)) | bevel(all, 0.05, 3) | add(box(0.16, 0.16, 0.14, at=(0, -0.5, 0.74)) | bevel(all, 0.03, 2))
  | add(cyl(0.02, 0.44, axis="x"), at=[(0, -0.33, 0.64), (0, 0.33, 0.64)]) | red()
upper_LF = upper(0.19, -0.33)
upper_RF = upper(-0.19, -0.33)
upper_LH = upper(0.19, 0.33)
upper_RH = upper(-0.19, 0.33)
lower_LF = lower(0.19, -0.33) | joint("upper_LF", "revolute", axis="x", limits=(0, 150), pivot=(0.19, -0.33, 0.32))
lower_RF = lower(-0.19, -0.33) | joint("upper_RF", "revolute", axis="x", limits=(0, 150), pivot=(-0.19, -0.33, 0.32))
lower_LH = lower(0.19, 0.33) | joint("upper_LH", "revolute", axis="x", limits=(0, 150), pivot=(0.19, 0.33, 0.32))
lower_RH = lower(-0.19, 0.33) | joint("upper_RH", "revolute", axis="x", limits=(0, 150), pivot=(-0.19, 0.33, 0.32))
[[animate("trot", "upper_"+leg, keys(phase, 0), ease="linear", loop=true), animate("trot", "lower_"+leg, keys(phase, 1), ease="linear")] for leg, phase in [("LF", 0), ("RH", 0), ("RF", 0.5), ("LH", 0.5)]]
```

- `A`, `B` are thigh and shin from joint to joint, `HIP` the height of the hip above the ankle while walking. Keep it 5 to 15 % below `A + B`: a leg at full stretch has nothing left to give and snaps.
- `fwd` moves the foot back at constant speed while it stands, then forward in a soft arc. Speed is `2*REACH/(DUTY*T)`.
- For a knee that bends the other way, subtract the `acos` in `hip` and take the negative of `knee` (and swap the limits). In a dog the front elbow points back and the knee behind points forward.
- The other gaits only change `DUTY` and when each leg starts, as a share of the cycle:

| Gait | Left hind | Left fore | Right hind | Right fore | Share on the ground |
|---|---|---|---|---|---|
| Walk | 0 | 0.25 | 0.5 | 0.75 | 0.6 to 0.8 |
| Amble | 0 | 0.2 | 0.5 | 0.7 | 0.5 to 0.7 |
| Trot | 0 | 0.5 | 0.5 | 0 | 0.5 or less |
| Pace (camel) | 0 | 0 | 0.5 | 0.5 | 0.5 or less |
| Bound (rabbit) | 0 | 0.5 | 0 | 0.5 | under 0.5 |

Six legs: two groups of three (front and back of one side with the middle of the other), at 0 and 0.5. Eight legs: neighbours half a cycle apart. Above 0.5 on the ground there are always feet down and it walks; below, it flies between steps and the body needs an up and down.

## 6. Idles, Breath, Tails

A character that stands perfectly still looks switched off. An idle needs little: breath, a shift of weight, something loose that follows. 3 to 6 seconds, nothing in it that the eye can catch repeating.

```marmor
# An idle: the ribs breathe, the tail waves with a lag of 1/8 of the cycle per bone. 4 s loop, two breaths per wave.
def on_spine(t) = (0, t, 0.42 + 0.05*sin(2.2*t))
_r = [(0, 0.07), (0.1, 0.15), (0.2, 0.13), (0.3, 0.2), (0.42, 0.22), (0.55, 0.17), (0.7, 0.09), (0.85, 0.05), (1, 0.015)]
_tail = ["tail0", "tail1", "tail2", "tail3", "tail4"]
_legs = [("leg_FL", 0.11, -0.45), ("leg_FR", -0.11, -0.45), ("leg_HL", 0.13, 0.1), ("leg_HR", -0.13, 0.1)]
def leg(x, y) = tube([(x, y, 0.42), (x*1.15, y, 0.2), (x*1.15, y, 0.06)], r=[0.08, 0.05, 0.06], segs=16, cap="round")
creature = tube([on_spine(-1 + i*0.1) for i in range(27)], r=_r, segs=24, cap="round")
  | add(leg(0.11, -0.45)) | add(leg(-0.11, -0.45)) | add(leg(0.13, 0.1)) | add(leg(-0.13, 0.1)) | smooth()
  | mat("hide", color="#7C8F5A", roughness=0.7)
  | armature([("body", on_spine(-0.5), on_spine(0.4)), ("ribs", (0, -0.15, 0.36), (0, -0.15, 0.56), "body")]
      + [(_tail[k], on_spine(0.4 + 0.24*k), on_spine(0.64 + 0.24*k), "body" if k == 0 else _tail[k - 1]) for k in range(5)]
      + [(n, (x, y, 0.42), (x*1.15, y, 0), "body") for n, x, y in _legs], falloff=4)
def sway(k) = [(4*i/16, (0, 0, (5 + 3*k)*sin(2*pi*(i/16 - k/8)))) for i in range(17)]
[animate("idle", _tail[k], turn=sway(k), loop=true) for k in range(5)]
animate("idle", "ribs", scale=[(0, (1, 1, 1)), (0.8, (1.06, 1, 1.05)), (2, (1, 1, 1)), (2.8, (1.06, 1, 1.05)), (4, (1, 1, 1))])
```

- **Give the ribs a bone of their own**, a child that has no children. Scale the spine and the head grows with every breath.
- **In is quicker than out:** 40 % of the time in, 60 % out. An adult at rest breathes 12 to 20 times a minute, a small animal faster, a dragon every 8 seconds.
- **A chain follows its root.** Every bone does what the one before did, a little later and a little more: the lag (`k/8`) makes the wave, the growing angle (`5 + 3*k`) the whip. Ropes, hair, ears, antennas, tentacles, coat tails: the same line.
- **Legs need bones even if they never move.** Without them the feet take weight from ribs and tail and slid 15 mm in this creature; with four leg bones, 0.01 mm.
- Offset arms and breath by a quarter of a cycle; nothing on a body peaks at the same moment.
- Fish wave from side to side, whales and dolphins up and down.

## 7. Loops and Engines

- **A loop ends on its first value**, and everything inside runs a whole number of times. `sin(2*pi*(i/n + phase))` over `i = 0..n` always does. Marmor refuses a loop that does not close, full turns excepted.
- The last key is the first one again, not an extra pause: 16 steps are 17 keys.
- A loop must close in speed too: in a cycle of many keys the step across the seam must be as large as its neighbours.
- **What the clip carries** (sword in the hand, lamp on the crane, flash at the muzzle) hangs on a `socket` of the part or bone. In the engine it then follows by itself.
- One clip, one purpose: `open` and `close`, not `open_close`. `idle`, `walk`, `run`, `attack` with the same bones and the same first pose, so that the engine can fade between them.
- **Attacks:** the pause before the hit warns the opponent, the time after it is the price. Players feel a long start as lag, so shorten that first and put the weight into the follow-through.

`.glb` has no word for "loop". Marmor writes `marmor_loop` into the clip's `extras`; each engine still wants to be told:

| Program | Clips arrive as | Loop, or stop at the end |
|---|---|---|
| three.js | `gltf.animations`, played by an `AnimationMixer` | Loops by default. For a door: `action.setLoop(THREE.LoopOnce); action.clampWhenFinished = true`, and `reset()` before playing again |
| Godot | An `AnimationPlayer` | A clip whose name begins or ends with `loop` or `cycle` loops: call it `walk_loop` |
| Unity, glTFast | Legacy `Animation` clips, or Animator clips imported in the editor, which need a controller of your own | `clip.wrapMode = WrapMode.Loop` (Legacy) |
| Unreal | Animation Sequences for skeletons | On the player. People report clips that arrive broken in some versions: import one short clip first. A door on a joint is easier turned in the Blueprint |
| Blender | Actions | A *Cycles* modifier |
| USD | Variant set `Clip` on the root, 24 time codes per second | The player's choice |

Only Blender was tried here; the rest is from documentation, for Unreal from its forum. Bone names that engines know: `marmor-characters`.

## 8. Moves for a Playable Figure

From one astronaut with a jetpack, about thirty clips, played in Unity.

**One-shots**

- **Lead a jump by the centre of mass, not by the hips.** Draw its height over time (never below 0 g while the soles stand), solve the hips so that the weighed figure follows, then the legs. Take-off speed and load come out as numbers: here 2.7 m/s and 4.1 times the weight.
- **No fade into a landing.** The clip begins with a body that still falls; a fade of 0.1 s mixes it with a standing one and the hips jump. Cut hard, and let the clip start in the last pose of the air loop.
- **A loop cannot start in a stretched push-off pose.** Put a short clip between them (0.3 s), or the loop has to repeat the stretch.
- **Join two moves by letting the difference die out:** take the difference in pose and in joint speed at the seam, add it to the new clip and fade it.
- **A blow that sticks and a blow that passes are one clip up to the hit.** The game changes over at the hit with a hard cut.
- **A tool in both hands leads, the hands follow.** Key the place and two directions of the tool, then reach with both arms. Blending two poses instead put a rifle's stock through the chest.
- **An elbow snaps when the hand comes from out of reach:** 7 to 45 degrees in 17 ms. From 94 % of the arm's length on let the arm follow less and less.

**On the ground**

- **Roll the boot, do not pin the ankle.** Take the way of the ankle from the sole points that touch the ground: 0.3 to 0.6 cm of slide, with a pinned ankle and a bending toe 1.9 to 3.2.
- **Look at the speed of the knee, not only at its angle.** A curve that looked fine beside the measured one fell from 260 to 50 and rose to 320 degrees per second within 50 ms: that is the popping knee.
- **Test on a slope with the foot IK of the game,** not only on flat ground. A slide with 11 degrees of knee on the flat had 108 on a slope of 52.
- **The feet decide what the hips may do.** Turn the hips, then the foot, then the arm; the other way round the thigh twists.

**Aiming**

- An upper-body mask alone does not aim: the legs of the walk turn the hips, and the rifle pointed 59 degrees aside although each clip was clean. The game must correct the back, measured from the root and not from the weapon.
- Breath belongs to the ribs, not to the upper chest: 1 degree there moved the muzzle by 0.6.
- Give a part of the pitch to the arms when something hangs on the back, and test yaw and pitch together: 30 left and 45 up were free alone and collided together.

**Hands that take hold of something** (door, handlebar, ladder)

- **Lock the hand to the thing only while it holds it.** On the way there and back it keeps the turn against the forearm that it has in the first and last moment of the hold. Without this rule a hand spun at 21,000 degrees a second, with it at 1,000 to 1,500.
- **Do not write the way of the elbow by hand.** At each moment try some 48 places on the circle the elbow can take, and choose the way with the least twist: from 176 degrees down to 45.
- **What a hand holds lies beside or in front of the shoulder, never behind it.** A roof handle 0.55 m behind looked right in the picture and was far outside what a shoulder can do.
- **No leg longer than 0.985 of its length,** or thigh and shin jump in their twist. Lower the hips by 2 to 3 cm.
- Beside a motorbike the body turns about 30 degrees towards it. At 60 the hand on the grip bends 99.
- **A leg that swings in over a sill** needs the knee 35 to 40 degrees outwards, and the boot hangs on the shin, not on a fixed direction.
- **"Is this point inside the body?"** cannot be read from the nearest face: beside thin ribs, points in the air count as inside. Count how often the closed surface winds round the point.

**Into Unity's Humanoid**

- **One-shots need 120 keys a second, loops 60.** Unity draws curves between keys, Marmor straight lines: with 60 the sole slid 1.05 cm in the push-off, with 120 0.31.
- **A finger has four numbers there.** A grip made of free bone turns comes back changed (thumb 35 mm off). Solve grips inside the muscle values, or set the last joints by script after the animation.
- **Look at the muscle values before you bake a clip:** they should stay within -1 and 1, without a jump between two keys. Turning the elbow 40 degrees further out brought one from -2.9 to -1.4 without moving the hand.
- Bake root rotation, height and place into the pose, height *not* from the feet, or the soles leave the ground.
- **A finished figure from a file:** `load("figure.glb")` keeps its bones and weights, so `pose()` and `animate()` find the bones by name; `clips=true` brings its movements as well, and new clips join them. Place the part afterwards with `move()` and `rot()`.

## 9. Films, Turntables, Checks

```bash
marmor render robot.marmor --scene --out trot.gif --view right@trot --size 480            # the clip, from the side
marmor render robot.marmor --scene --out turn.gif --view iso --size 480                   # one turn of the model in 5 s
marmor render robot.marmor --scene --out hero.gif --view iso+photo=16+light=soft@trot --size 480
ffmpeg -i hero.gif -vf "scale=trunc(iw/2)*2:-2" -pix_fmt yuv420p hero.mp4                 # for sites that want video
```

A thing that opens and shuts (a tent, a door, a hatch) shows best from one fixed camera, there and back: `--view iso@unfold --eye X,Y,Z --look X,Y,Z --size 960x720 --out unfold.gif`, once for each clip. The script is worked out once for the whole clip, not once per picture. Then join the pictures: the clips in order, half a second to a second of rest between them, and the same pictures backwards.

For a real film: 24 pictures a second as `.png`, then a video program:

```bash
for i in $(seq 0 23); do
  marmor render walk.marmor --scene --out f_$(printf %03d $i).png --size 1080 --view "iso+photo=64@walk:$(awk "BEGIN{print $i/24*1.02}")"
done
ffmpeg -framerate 24 -i f_%03d.png -c:v libx264 -crf 16 -pix_fmt yuv420p walk.mp4
```

- **Side view for walks, front view for swing of arms and hips, top view for tails.** The nice three-quarter view hides sliding feet.
- Show a client the clip and a turntable. A still hides what is good about a mechanism.

Before you hand over:

- [ ] Four moments looked at from two sides, then the film at real speed
- [ ] No part passes through another: `clearance()` on turned copies at the start, just after it, at the middle and at the overshoot (`marmor-game-assets`, section 3)
- [ ] A foot on the ground stands still, or moves back at exactly the speed noted for the clip
- [ ] Nothing starts and stops at the same moment as everything else
- [ ] Falls follow the parabola; nothing lands on a cushion
- [ ] The loop runs three times without a jerk
- [ ] Names, length, loop and speed of every clip in the hand-over note

| You see | Cause | Fix |
|---|---|---|
| Floaty, no weight | `smooth` on a fall; too slow for its size | Parabola with `linear`; section 2 |
| Stiff, robotic | Everything starts and stops together | Shift lines by 0.05 to 0.15 s, add overshoot |
| Feet slide | Angles guessed, or speed does not fit | Section 5; the speed formula |
| Knee snaps | Leg at full stretch | Lower `HIP`, shorter `REACH` |
| Jerk once per loop | First and last pose equal, but not the speed | Same step across the seam |
| Whole body breathes, head grows | `scale` on a bone with children | A leaf bone for the ribs |
| Door goes through its frame | Pivot in the middle of the panel, or wrong sign | Pivot on the outer face, `clearance` |
| Skin tears or folds at a joint | Too few edge loops, weights | `marmor-characters`, section 4 |
| Error "outside its limits" | The overshoot | Wider `limits` |
| A shape cuts through the thing below it halfway | A shape key moves in a straight line | An in-between key, or a bone (`marmor-faces`, section 4) |

**What Marmor does not do:** solve IK or physics for you, animate materials or lights, `.fbx`. For cloth, crowds and motion capture take the `.glb` or `.blend` to Blender.

## Sources

[Joint angles in walking](https://en.wikipedia.org/wiki/Lower-limb_walking_pattern) · Walking pace, step and stance: [table](https://pmc.ncbi.nlm.nih.gov/articles/PMC1866234/table/T1), [Normal gait](https://medicine.missouri.edu/sites/default/files/pm-r/Normal_Gait.pdf) · [Walk cycle poses](https://www.adobe.com/creativecloud/animation/discover/animation-walk-cycle), [in 12 steps](https://www.pluralsight.com/blog/tutorials/12-steps-walk-cycle-animation) · [Gaits of four and six legs, UCSD](https://cseweb.ucsd.edu/classes/wi17/cse169-a/slides/CSE169_13.pdf) · Size and speed: [Kram and others 1997](https://www.sfu.ca/locomotionlab/assets/dynsimwalk1997.pdf), [walk to run](https://en.wikipedia.org/wiki/Transition_from_walking_to_running) · [Animation principles in games](https://www.gamedeveloper.com/production/the-12-principles-of-animation-in-video-games) · [three.js AnimationAction](https://threejs.org/docs/pages/AnimationAction.html) · [Godot import names](https://docs.godotengine.org/en/stable/tutorials/assets_pipeline/importing_3d_scenes/node_type_customization.html) · Unity: [glTFast](https://docs.unity3d.com/Packages/com.unity.cloud.gltfast@7.0/manual/features.html), [Legacy animation](https://docs.unity3d.com/Manual/Animations.html) · [Unreal glTF](https://dev.epicgames.com/documentation/en-us/unreal-engine/importing-gltf-files-into-unreal-engine). Falls, pendulums and wheels: physics. Slip and drift figures: measured with Marmor.
