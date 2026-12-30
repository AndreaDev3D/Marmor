---
name: marmor-characters
description: People, creatures and robots that get rigged and animated, built with Marmor - proportions, A-pose or T-pose, edge loops and pivots at the joints, bone names (Unreal, Unity Humanoid, Mixamo, VRM, Godot, Roblox), weights, twist bones, hands, eyelids and faces, clothes over skin, robots with rigid parts on one skeleton, extreme poses as a test, levels of detail. Use when the user asks for a character, a person, an NPC, an avatar, a humanoid, a base mesh, a hand, a face, a robot, a mech or a creature that must be rigged, skinned, posed, animated or sent to Mixamo, VRM, VRChat, Roblox, Unity or Unreal.
---

# Characters in Marmor

A character is judged when it moves: joints first, shape second, surface last. Sculpting muscles, folds and hide and carrying them onto the game mesh is in `marmor-organic`; moving machine parts without bones in `marmor-game-assets`, section 5.

Order: height and proportions, cage in the rest pose, bones, weights, test poses, and only then sculpt, paint and bake.

## 1. Proportions

Fix the height, then measure everything as a part of it. Front faces -Y, soles at z = 0, the character's left is +X.

| Style | Height in heads |
|---|---|
| Average adult | 7.5 (head 24 cm at 180 cm) |
| "Ideal" figure in drawing books | 8 |
| Heroic, comic | about 9 |
| Newborn | 4 |

Fewer heads read as younger or as a cartoon. Joint heights of an adult, as parts of the height:

| Shoulder | Elbow | Wrist | Fingertips | Hip | Knee | Ankle |
|---|---|---|---|---|---|---|
| 0.818 | 0.630 | 0.485 | 0.377 | 0.530 | 0.285 | 0.039 |

Upper arm 0.186, forearm 0.146, hand 0.108; shoulder joints 0.259 apart, hip joints 0.191. A child is not a small adult: the head stays large.

**A stylised figure still needs true joints.** Change head, hands and feet as you like, but keep both legs equal and hip, knee and ankle in one line from the front.

## 2. Rest Pose

- **A-pose, arms about 45 degrees down:** for realistic people and sleeves. Nearer the middle of the shoulder's range, so it is distorted less.
- **T-pose:** VRM requires it (arms along X, palms down, fingers straight, feet forwards, soles at 0). Unity sets up its Humanoid avatar in it.
- Mixamo wants a neutral, symmetric figure at the origin, nothing else in the file, no gaps between body parts. Roblox takes I, A or T.
- **Never model the arms against the body.** Automatic weights tie the hand to the thigh.
- **`pose` moves the bones too**, and the result is the new rest pose in the file. Build in an A-pose, deliver a T-pose with one line: `tpose = body | pose([("LeftUpperArm",(0,-45,0)), ("RightUpperArm",(0,45,0))], preserve_volume=true)`.

## 3. A Base Body

`skin` grows a quad mesh round a stick figure, so shoulders and hips come out with clean loops. Each point has two radii: half width and half depth.

```marmor
units("cm")
H = 180
def arm(s, t, y=0) = (s*(0.115 + 0.707*t)*H, y, (0.812 - 0.707*t)*H)   # t along the arm, 45 degrees down
def leg(s, y, z) = (s*0.058*H, y, z*H)
def both(a) = join_paths(a, a | scale(-1, 1, 1))
_trunk = [(0,0,0.53*H), (0,0,0.61*H), (0,-0.5,0.7*H), (0,0,0.785*H), (0,0,0.838*H), (0,-0.5,0.868*H), (0,-1.5,0.905*H), (0,-1.5,0.95*H), (0,-1,H)]
arms = both([arm(1,0), arm(1,0.075), arm(1,0.156), arm(1,0.186), arm(1,0.216), arm(1,0.3), arm(1,0.332), arm(1,0.375), arm(1,0.44)])
legs = both([leg(1,0,0.45), leg(1,0,0.385), leg(1,0,0.315), leg(1,0,0.285), leg(1,0.5,0.255), leg(1,1.5,0.2), leg(1,1.5,0.08), leg(1,1,0.046), leg(1,-10,0.032), leg(1,-18,0.023)])
def chain(a, n) = [(a + i, a + i + 1) for i in range(n)]
r_arm = [(8,8.5),(6.5,7.5),(5.6,6),(5.4,6),(5.8,6),(3.8,3.8),(3.6,3.2),(5.5,2),(4,1.6)]
r_leg = [(8.8,9.5),(8.4,9.5),(7,8),(7.1,8),(6.6,7.5),(7,8.5),(4.6,5.5),(5,7),(6.2,4),(5.4,2.4)]
_skin = skin(join_paths(_trunk, arms, legs), edges=join_paths(chain(0,8), [(3,9)], chain(9,8), [(3,18)], chain(18,8), [(0,27)], chain(27,9), [(0,37)], chain(37,9)),
  radius=join_paths([(17,12.5),(15,11),(17,11.5),(12,11),(7,7),(6.8,7.5),(8.5,11),(9.5,12),(6,8)], r_arm, r_arm, r_leg, r_leg))
body = _skin | subsurf(1) | smooth() | mat("grey", color="#B9B2A8", roughness=0.7)
  | armature(bones=[("Hips",(0,0,0.53*H),(0,0,0.6*H)), ("Spine",(0,0,0.6*H),(0,0,0.67*H),"Hips"), ("Chest",(0,0,0.67*H),(0,0,0.82*H),"Spine"),
     ("Neck",(0,0.5,0.82*H),(0,0,0.87*H),"Chest"), ("Head",(0,0,0.87*H),(0,0,H),"Neck"),
     ("LeftShoulder",(3,0,0.8*H),arm(1,0),"Chest"), ("LeftUpperArm",arm(1,0),arm(1,0.186,-2.7),"LeftShoulder"), ("LeftLowerArm",arm(1,0.186,-2.7),arm(1,0.332),"LeftUpperArm"), ("LeftHand",arm(1,0.332),arm(1,0.44),"LeftLowerArm"),
     ("RightShoulder",(-3,0,0.8*H),arm(-1,0),"Chest"), ("RightUpperArm",arm(-1,0),arm(-1,0.186,-2.7),"RightShoulder"), ("RightLowerArm",arm(-1,0.186,-2.7),arm(-1,0.332),"RightUpperArm"), ("RightHand",arm(-1,0.332),arm(-1,0.44),"RightLowerArm"),
     ("LeftUpperLeg",leg(1,0,0.51),leg(1,4.5,0.285),"Hips"), ("LeftLowerLeg",leg(1,4.5,0.285),leg(1,1,0.05),"LeftUpperLeg"), ("LeftFoot",leg(1,1,0.05),leg(1,-10,0.03),"LeftLowerLeg"), ("LeftToes",leg(1,-10,0.03),leg(1,-18,0.023),"LeftFoot"),
     ("RightUpperLeg",leg(-1,0,0.51),leg(-1,4.5,0.285),"Hips"), ("RightLowerLeg",leg(-1,4.5,0.285),leg(-1,1,0.05),"RightUpperLeg"), ("RightFoot",leg(-1,1,0.05),leg(-1,-10,0.03),"RightLowerLeg"), ("RightToes",leg(-1,-10,0.03),leg(-1,-18,0.023),"RightFoot")], weights="heat")
features(body)
```

902 quads, 21 bones. A block-out: move points, change radii, then sculpt `_skin | subsurf(3)` and bake it onto the body.

- "cage passes through itself near (...)" names the place: two limbs start too close together. Move them apart or make the first radius smaller.
- Put a point on every joint **and one shortly before and after it**. They become the loops.

## 4. Joints: Loops and Pivots

Measured with Marmor on a limb of radius R, 12 sides, bent with ordinary linear weights:

| Rows across the joint | Pivot | Volume kept at 90 / 120 degrees | Bends until the skin meets itself |
|---|---|---|---|
| 1 | middle of the limb | 85 / 78 % | 140, but flat as a hose |
| 3, at 0 and ±R | middle | 94 % / - | 100 |
| 3, at 0 and ±R | 0.4 R towards the crease | 97 / 94 % | 120 |
| 5, within ±1.2 R | 0.4 R towards the crease | 100 / 97 % | 120 |
| 5, within ±1.2 R | 0.7 R towards the crease | 102 / 99 % | 150 |

- **Three rows at least, five where the camera comes close.**
- **Shift the pivot towards the side that folds**: to the back at the knee, to the front at the elbow, to the palm in a finger. In the body above this alone took the knee from 60 to 100 degrees and the elbow from 100 to 130.
- A row weighted 50/50 is squeezed to cos(angle/2): 71 % of its thickness at 90 degrees, 50 % at 120. That is the "bent hose" look.

Real joints, average adult, are the test pose: elbow 145 to 150 degrees, knee 138 to 142, hip 130 to 134 forwards and 17 backwards, shoulder 170 forwards and up, forearm twist about 80 palm down and 88 palm up, ankle 14 up and 55 to 62 down.

- **Shoulder:** loops run round the arm and over the top of the shoulder to the neck. Lift an arm partly with the collar bone; turning only the upper arm crushes the armpit.
- **Hip:** the loop follows the groin, high outside, low inside.
- **Poles** (points with 5 or more edges) belong beside a joint, on the chest, the shoulder blade or the seat, never in the crease.

## 5. Bones and Names

Use the names of the target from the start.

| Part | Unity Humanoid, Godot | Unreal mannequin (UE5) | Mixamo (`mixamorig:` in front) |
|---|---|---|---|
| Pelvis | `Hips` | `pelvis` | `Hips` |
| Back | `Spine`, `Chest`, `UpperChest` | `spine_01` to `spine_05` | `Spine`, `Spine1`, `Spine2` |
| Neck, head | `Neck`, `Head` | `neck_01`, `neck_02`, `head` | `Neck`, `Head` |
| Collar bone | `LeftShoulder` | `clavicle_l` | `LeftShoulder` |
| Arm | `LeftUpperArm`, `LeftLowerArm`, `LeftHand` | `upperarm_l`, `lowerarm_l`, `hand_l` | `LeftArm`, `LeftForeArm`, `LeftHand` |
| Finger | `LeftIndexProximal`, `...Intermediate`, `...Distal` | `index_01_l` to `index_03_l` | `LeftHandIndex1` to `4` |
| Leg | `LeftUpperLeg`, `LeftLowerLeg`, `LeftFoot`, `LeftToes` | `thigh_l`, `calf_l`, `foot_l`, `ball_l` | `LeftUpLeg`, `LeftLeg`, `LeftFoot`, `LeftToeBase` |

VRM writes Unity's names with a small first letter. Unity and VRM need the same 15: hips, spine, head, and per side upper arm, lower arm, hand, upper leg, lower leg, foot.

- A bone's head sits **on the pivot**, its tail on the next pivot. Unreal's skeleton has a `root` on the ground above the pelvis.
- Rest scale is 1 everywhere, never negative.
- **4 influences per vertex** is what the `.glb` carries, Unity's default and Roblox's limit.
- Every vertex needs a bone, and in Roblox none may hang on the root. One without a weight stays behind and draws a long spike.
- **Look at the skeleton in the body:** `--view front+rig` draws every bone with its name, `right+wire+rig@walk:0.3` the mesh lines around it in a pose. A knee bone between two edge loops instead of on one shows at once.
- **Hands need sockets.** `socket("hand_R_grip", bone="hand_r", at=(x, y, z), facing="front")`: in the middle of the closed fist, not at the wrist. Give every character of a game the same names and the same direction, and every item fits every hand (`marmor-weapons-props`, section 3). Usual ones: `hand_R_grip`, `hand_L_grip`, `back`, `hip_L`, `hip_R`, `head_top`, `eyes` for the first-person camera.
- **Hang a thing on what holds it, not on what it surrounds.** A space helmet is locked to the neck ring, and the ring sits on the chest: on the `Head` bone the helmet lifts off its ring at the first nod. Give it a bone of its own with the chest as parent, the head of the bone in the middle of the ring, the tail along the ring's axis. The head then moves freely inside, and a small script turns the helmet about that axis with part of the head's turn. The same goes for a backpack (chest, not collar bones) and a holster (hips, not thigh, unless it is strapped there).
- `weights="heat"` for a body, `weights="none"` with `vgroup(..., expr=)` for lids, sleeves and machines.

**Twist bones.** A forearm that turns with only a hand bone wrings like a sweet wrapper. Extra bones along the limb share the turn. Thinnest radius left, measured on a forearm:

| Twist | No twist bone | 1 | 2 | 3 |
|---|---|---|---|---|
| 90 degrees | 72 % | 94 % | 97 % | 99 % |
| 150 degrees | 28 % | 82 % | 93 % | 96 % |

Two per segment is Unreal's choice (upper arm, forearm, thigh, calf). They hang side by side on the limb bone, not one on the other. The engine must turn them, each by its share.

**Half-way bones.** A row weighted half and half goes flat in a deep bend. One extra bone in the elbow and one in the knee, turned by half of the joint, cures it. Width left at the joint, measured on a sleeve of radius 6 with 12 cm of blend:

| Bend | Two bones | With the half-way bone |
|---|---|---|
| 90 degrees | 71 % | 93 % |
| 110 degrees | 58 % | 89 % |
| 130 degrees | 43 % | 86 % |

```marmor
units("cm")
# e: the share a point has of the forearm, 0 to 1 across the elbow at x = 0
def e() = min(1, max(0, 0.5 + x/12))
_arm = revolve([(6, -24 + 2*i) for i in range(25)], segs=16) | rot(0, 90, 0)
sleeve = _arm | armature(bones=[("UpperArm",(-25,0,0),(0,0,0)), ("LowerArm",(0,0,0),(25,0,0),"UpperArm"), ("Elbow",(0,0,0),(4,0,0),"UpperArm")], weights="none")
  | vgroup("UpperArm", expr="max(0, 1 - 2*e())") | vgroup("Elbow", expr="1 - abs(2*e() - 1)") | vgroup("LowerArm", expr="max(0, 2*e() - 1)")
  | pose([("LowerArm",(0,0,-110)), ("Elbow",(0,0,-55))], contact=true)
```

The half-way bone is a child of the **upper** bone. Elbow pads and knee cushions hang on it as well: a knee pad that stood 5.7 cm off the bent knee stayed at 1.3.

**Driven bones** are those no clip knows: half-way and twist bones, a cuff ring, belt pouches, a helmet. Write one small script that turns them after the animation, and give your own test pictures the same rules, or they look worse than the game.

- **Pouches on a belt** need a hinge of their own at the belt loop. In front they swing with the thigh; at the side they turn **outwards** (a quarter of the thigh's lift, plus 1.6 times its spread). Without that, 8 cm of pouch vanish in the leg of a rider.
- **Take the rest pose from the skin's bind matrices, never from the first frame.** A character created sitting would otherwise take sitting for standing.
- **Shade in several poses:** `game_ready(..., ao_pose=["rest", "shade:0", "deep:0"])` keeps the lightest value, so only what is dark in all of them stays dark. One pose is wrong either way: at rest the cushion under a knee plate is black, half bent the back of the knee and the groin are. Cleared all of it on our figure: `shade` with thighs at 45, knees at 60, elbows at 45 degrees, fingers half bent, and `deep` with 85, 112 and 95. Helper bones (knee, elbow, pouch) need their own keys in these clips. Then look at it kneeling, from behind, and at the groin from below: a picture from the front at rest shows none of it.
- **A kneeling pose stands on three points:** front sole, rear knee, rear toes. Set by eye, one of them carries and the other two hover. Find the lowest vertex of each and turn thigh and shin until all three heights are equal. Ours, with a stiff boot and a knee plate: front thigh and knee 82 degrees each, rear thigh 8, rear knee 105, foot 12 and toes 38 bent.
- **Hard things get one bone, weight 1.** A steel plate or toe cap that shares the weights of the leather around it bends like rubber. Put the fold of the leather between the hard pieces.
- **A strap round an ankle** moves cross-section by cross-section as one piece: all points of one section share their weights, or the strap changes its width.
- **A plate and its cushion on different bones drift apart,** 2.9 cm at a knee bent by 90 degrees. Give the plate a deep upper wall that hides the gap.

## 6. Clothes Over Skin

**Leave out the skin under the cloth.** Two layers that bend together break through somewhere. Let the body end a few centimetres inside the opening, and copy both weights from one hidden limb:

```marmor
units("cm")
def rig(p) = p | armature(bones=[("upperarm_l",(0,0,0),(0,-2.5,-33)), ("lowerarm_l",(0,-2.5,-33),(0,0,-60),"upperarm_l"),
  ("lowerarm_twist_02_l",(0,0,-44),(0,0,-48),"lowerarm_l"), ("lowerarm_twist_01_l",(0,0,-52),(0,0,-56),"lowerarm_l"), ("hand_l",(0,0,-60),(0,0,-70),"lowerarm_l")], weights="none")
_arm = revolve([(0,-78), (1.6,-77.5), (2.6,-73), (3,-66), (2.7,-61), (2.8,-58), (3.3,-53), (3.9,-48), (4.4,-43), (4.6,-38), (4.4,-35.5), (4.4,-33), (4.5,-30.5), (4.8,-28), (5.2,-20), (5.6,-10), (5.4,0), (0,1)], segs=16)
  | scale(1, 0.9, 1) | attr("low", expr="clamp(0.5 - (z + 33)/8, 0, 1)") | vgroup("upperarm_l", expr="1 - low")
  | vgroup("lowerarm_twist_02_l", expr="max(0, 1 - abs(z + 44)/8)") | vgroup("lowerarm_twist_01_l", expr="max(0, 1 - abs(z + 52)/8)") | vgroup("hand_l", expr="clamp((-52 - z)/8, 0, 1)")
  | vgroup("lowerarm_l", expr="max(0, low - lowerarm_twist_02_l - lowerarm_twist_01_l - hand_l)") | vgroup_normalize()
forearm = _arm | intersect(box(20, 20, 40, at=(0,0,-68))) | smooth(60) | mat("skin", color="#C98F72", roughness=0.6) | data_transfer(_arm, data=["vgroups"], vert_mapping="polyinterp_nearest") | rig()
sleeve = revolve([(4.6,-54), (5.1,-54.3), (5.2,-53.6), (5.3,-51), (5.7,-45), (6,-39), (6.1,-36), (6,-33), (6.2,-30), (6.4,-27), (6.8,-19), (7.2,-9), (7.1,1), (6.7,1), (6.8,-9), (6.4,-19), (6,-27), (5.8,-30), (5.6,-33), (5.7,-36), (5.6,-39), (5.3,-45), (4.9,-51), (4.6,-54)], segs=16)
  | scale(1, 0.95, 1) | data_transfer(_arm, data=["vgroups"], vert_mapping="polyinterp_nearest") | rig() | smooth(60) | mat("cloth", color="#3F5668", roughness=0.9)
clearance(sleeve, forearm)
```

`clearance` says 1.17 cm at rest, and 1.09 cm with the elbow at 90 degrees and the hand twisted by 80.

- **Straps lie on the cloth, so they take the cloth's weights** at each point, a little calmer across their width. A shoulder strap tied to the chest alone hung 2.7 cm in the air when the arm came down. Buckles and rivets get one single set of weights for each piece, or they bend.
- **A strap over a moving shoulder** gets a dark pad between cloth and webbing: the gap that opens when the arm hangs then reads as shade. Less arm weight on the webbing lowers its stretch (from 97 to 40 % in a run), but below that the sleeve comes through. Measure both and take the weight between.
- **A hose beside a limb** follows it by about 9 % in the middle and 0 at its ends (`sin²` along its length). More makes kinks.
  Lay the hose with the arm already hanging: the gap to the body in that pose decides the route.
- **Knee in thick trousers:** in front the blend sits 7 cm above the joint and is 14 cm wide, behind on the joint and 12 cm wide. At 90 degrees the front kept 6.2 cm of its radius instead of 4.4.
- **Shoulder plates** need a bone of their own on the shoulder joint. It undoes a third of the arm's turn when the arm hangs down and nothing when it goes forwards or up. Unity's Humanoid does not move extra bones: that takes a few lines of script. Try the figure without the plates too; it is often the better one.
- **Pouches and holsters stay stiff:** a hinge bone at the loop, one weight for the whole pouch, and it turns forwards as far as the thigh does, never backwards. Weights shared with the thigh squash it like rubber: 13.6 cm became 7.4 at 60 degrees.
- **Shade is baked in the rest pose.** Loose armour leaves a black patch on the cloth when it moves away. Look at arms down and sitting, not only at the T-pose.
- Copy weights with `data_transfer`, never compute them twice: `heat` gives a wide sleeve other values than the arm inside it.
- Rows of the sleeve sit at the heights of the arm's rows, or the sleeve cuts through the arm.
- Gloves, socks and tight shirts: same mesh, another material, no second layer.

### Folds, seams and patches

**Big folds belong in the edge loops, small ones in the sculpt.** Let the loops of the cage run along the large folds first. Sculpted strokes alone, on a cage that knows nothing of them, look like sausages.

Sculpt first, then paint into the same lines: paint without a fold under it reads as a stain. A stretched fold is three strokes on one path, a wide swell and two valleys 1.25 cm beside it:

```marmor
units("cm")
# a sleeve along x, radius 7: angle 0 on top, 90 in front. A pull runs slanting, its pressure fades at both ends
def pt(x, a, r=7) = (x, -r*sin(rad(a)), r*cos(rad(a)))
def pull(x0, a0, x1, a1, d=0) = [pt(x0 + (x1-x0)*t/12 + d, a0 + (a1-a0)*t/12) + (sin(pi*t/12),) for t in range(13)]
_runs = [(-13, 150, 5, 55), (-14, 125, -3, 45), (-2, 160, 13, 100)]
_low = [pull(a, b, c, e, 1.25) for a, b, c, e in _runs]
_high = loft([(-15 + 30*i/100, circle(7, segs=160)) for i in range(101)]) | rot(0, 90, 0)
  | sculpt([pull(a, b, c, e) for a, b, c, e in _runs], brush="draw", radius=1.9, strength=0.8)
  | sculpt(_low, brush="draw", radius=1.3, strength=0.78, direction="subtract")
  | sculpt(_low, brush="draw_sharp", radius=0.8, strength=0.72, direction="subtract")
sleeve = _high | smooth(180) | smart_mat("canvas", color="#F0E6D2", dirt=0.15, scale=45)
  | paint("#8C6A49", stroke=_low, radius=0.55, opacity=0.13, roughness=0.95)
  | paint("#8A6E52", stroke=[[pt(-15, 90, 6 + k/10), pt(15, 90, 6 + k/10)] for k in range(21)], radius=0.09, opacity=0.75, roughness=0.95)
bake(resolution=1024)
```

- **Few, long and slanting.** Nine folds on an upper arm (three from the armpit over the front, two over the back, two at a strap, two at the elbow) read as cloth; sixteen rings cancelled each other out.
- **A seam crosses the folds in a straight line** when it is a wall: the same stroke at many depths, from under the cloth to above it, no further apart than 1.2 times the radius, as in the last layer. With `snap=true` it wobbles and breaks. Brown, not black, a small ridge beside it and one row of stitches.
- **A sewn-on patch:** fill it with nested outlines (radius 0.5, 0.6 cm apart), `blend="multiply"` and a light tint such as `#F1E8DB`: the grain stays. A normal layer looks like plastic. Space stitches by real length, so that a whole number fits.
- **Try one limb alone:** cut cage and sculpt to a box with `mask(sel="in_box(...)")`. A clay view took 6 seconds and a bake half a minute, against 4 to 10 minutes for a whole suit.

## 7. Hands

People look at a hand right after the face, and spot a wrong one at once. **Four equal straight tubes on a box read as sticks**, however well they are textured. What makes a hand:

- **Knuckles, webs and fingertips each lie on an arc**, highest at the middle finger. The little finger starts 1 to 1.5 cm lower and reaches the last joint of the ring finger.
- **Fingers fan out** from one point at the wrist: the little finger leans 5 to 7 degrees out, the index 4 the other way. Webs are narrow Vs: 3 mm open at the root, 6 to 9 at the tips.
- **A finger is widest at its root**, then thicker at each joint than between them: 1, 0.9, 0.83, 0.8 of the root width at first joint, middle link, tip. Its section is a rounded box with a flat pad, not a circle.
- **At rest a hand curls:** about 8 degrees at the knuckle, 12 and 8 at the two joints, more for the little finger, less for the index. Also in a T-pose. Straight fingers look dead.
- **The thumb grows from the wrist line, not from the side of the palm.** Its ball fills a third of the palm, the outer edge is one convex line from the wrist to the first joint, then a slight S to the tip. It is turned by 50 to 60 degrees, so you see its nail from the side. The tip ends level with the first link of the index.
- **The palm is a trapezoid,** 2.8 cm thick (5 in a work glove), hollow in the middle, with a second pad under the little finger.
- **Gloves:** the same hand 15 to 20 % wider, folds across the inside of each joint, seams along the sides of the fingers. Fingers stay fingers.

**Show the bare hand first,** from the back, the palm, the thumb side and along the fingers, beside the reference. Stitches, plates and wear come after someone has said yes to that picture; nothing you add later hides a bad hand.

The example keeps the cage and the shape apart: extrude straight rings 1 cm apart, then one `set_position` puts every ring where the tables say. Change a number, not the mesh.

```marmor
units("cm")
# 1. Straight cage. Every ring stands 1 cm from the last, so its place gives its number
def up(p) = p | extrude("cap", 1, mode="individual")
def out(p) = p | extrude("cap", 1, mode="region")
_palm = box(8.4, 2.8, 9.6, z0=0) | loop_cut((1,1.4,9.6), cuts=3) | loop_cut((4.2,1.4,4.5), cuts=3)
_thumb = _palm | extrude("x>4.1 and z<4.8", 1, mode="region") | out() | out() | out() | out() | out() | out() | out()
_cage = _thumb | inset("top and z>9.5", 0.12, individual=true) | extrude("inner", 1, mode="individual") | up() | up() | up() | up() | up() | up() | up() | up() | up()
  | attr("f", expr="clamp(floor((x + 4.2)/2.1), 0, 3)") | attr("r", expr="max(0, floor(z - 9.1))") | attr("q", expr="max(0, floor(x - 3.7))")
# 2. Fingers: little, ring, middle, index. Rings from the web to the tip, joints at 3.85 and 6.2
_t = [0, 0.55, 1.9, 3, 3.85, 4.7, 5.5, 6.2, 6.9, 7.8, 8.3]
_w = [0.95, 0.97, 1, 1.02, 1.08, 1, 0.95, 1, 0.93, 0.85, 0.54]
_d = [1.2, 1.15, 0.98, 0.92, 0.98, 0.9, 0.86, 0.86, 0.78, 0.62, 0.34]
_long = [0.76, 0.93, 1, 0.92]; _slim = [0.88, 0.97, 1, 1]; _fan = [-0.12, -0.045, 0.01, 0.07]; _curl = [1.3, 1.15, 1, 0.85]
def sgn(a) = clamp(a*1000, -1, 1)
def bow(f, a) = _curl[f]*a*pi/180
def along(f, t, a, b, c) = _long[f]*(a*min(t, 3.85) + b*clamp(t - 3.85, 0, 2.35) + c*max(0, t - 6.2))
def fx(f, t) = -3.15 + 2.1*f + _fan[f]*t*_long[f]
def fy(f, t) = -0.05 - along(f, t, sin(bow(f,8)), sin(bow(f,20)), sin(bow(f,28)))
def fz(f, t, s=0) = 9.6 - 0.075*(2.1*f - 4.05 + s)**2 + along(f, t, cos(bow(f,8)), cos(bow(f,20)), cos(bow(f,28)))
def lean(f, t) = bow(f, 8 + 12*clamp((t - 3)/1.7, 0, 1) + 8*clamp((t - 5.5)/1.4, 0, 1))
# 3. Thumb: middle, half width, half depth and turn of each ring; the first two are the ball
_tx = [4.2, 4.3, 5.2, 5.9, 6.25, 6.6, 7.05, 7.5, 7.85]; _ty = [-0.3, -0.5, -1, -1.4, -1.6, -1.75, -1.9, -1.95, -1.85]; _tz = [2.4, 3.2, 4.2, 5.4, 6.2, 7.15, 8.2, 9.25, 9.95]
_tw = [2.4, 2.25, 1.7, 1.33, 1.27, 1.08, 1.14, 1, 0.55]; _td = [1.5, 1.6, 1.45, 1.2, 1.15, 0.97, 0.98, 0.76, 0.36]
_ta = [90, 105, 78, 48, 34, 26, 24, 27, 30]; _tt = [0, 0, 14, 36, 48, 52, 55, 55, 55]     # lean outwards, turn about its own axis
def ta(i) = _ta[i]*pi/180
def v(i, y, z) = (2.4 - z)/2.4*_tw[i]*cos(_tt[i]*pi/180) + sgn(y)*_td[i]*(1.1 - 0.3*abs(2.4 - z)/2.4)*sin(_tt[i]*pi/180)
def u(i, y, z) = (z - 2.4)/2.4*_tw[i]*sin(_tt[i]*pi/180) + sgn(y)*_td[i]*(1.1 - 0.3*abs(2.4 - z)/2.4)*cos(_tt[i]*pi/180)
# 4. Palm: narrow wrist, arc of knuckles, hollow in the middle, ball of the thumb and heel of the hand
def ball(x, z, cx, cz, r) = max(0, 1 - ((x - cx)**2 + (z - cz)**2)/(r*r))
def palm(x, y, z) = (x*(1 - 0.3*max(0, 1 - z/7)), y*(1 + 0.3*max(0, 1 - z/7)) + clamp(-y*1000, 0, 1)*(0.55*ball(x,z,0,6,3) - 0.7*ball(x,z,2.4,2.8,3) - 0.45*ball(x,z,-3,2.6,3)), z - 0.075*(x - 0.9)**2*max(0, z - 2)/7.6 + 0.9*clamp(1 - 10*abs(x - 4.2) - 10*abs(z - 4.8), 0, 1))
def finger(f, r, x, y) = (fx(f,_t[r]) + (x + 3.15 - 2.1*f)/0.93*_w[r]*_slim[f], fy(f,_t[r]) + sgn(y)*_d[r]*_slim[f]*cos(lean(f,_t[r])), fz(f, _t[r], (x + 3.15 - 2.1*f)*max(0, 1 - _t[r]/3.3)) + sgn(y)*_d[r]*_slim[f]*sin(lean(f,_t[r])))
def thumb(q, y, z) = (_tx[q] + v(q,y,z)*cos(ta(q)), _ty[q] + u(q,y,z), _tz[q] - v(q,y,z)*sin(ta(q)))
def place(f, r, q, x, y, z) = finger(f, r, x, y) if r > 0 else (thumb(q, y, z) if q > 0 else palm(x, y, z))
def j(f, t) = (fx(f, t), fy(f, t), fz(f, t))
def fingers(f, n) = [("Right" + n + "Proximal", j(f,-1.2), j(f,3.85), "RightHand"), ("Right" + n + "Intermediate", j(f,3.85), j(f,6.2), "Right" + n + "Proximal"), ("Right" + n + "Distal", j(f,6.2), j(f,8.2), "Right" + n + "Intermediate")]
hand = _cage | set_position(expr="place(f, r, q, x, y, z)") | subsurf(1) | smooth() | mat("skin", color="#C98F72", roughness=0.6)
  | armature(bones=[("RightHand",(0,0,0),(0,0,7)), ("RightThumbMetacarpal",(2.4,-0.4,1.4),(6.2,-1.6,6.1),"RightHand"), ("RightThumbProximal",(6.2,-1.6,6.1),(7.05,-1.9,8.2),"RightThumbMetacarpal"), ("RightThumbDistal",(7.05,-1.9,8.2),(7.8,-1.85,9.9),"RightThumbProximal")]
     + fingers(0, "Little") + fingers(1, "Ring") + fingers(2, "Middle") + fingers(3, "Index"), weights="heat")
```

1,088 quads. Knuckles at 45 degrees, second joints at 60, last at 35 make a firm grip and pass the test: `pose([("RightIndexProximal",(45,0,0)), ("RightIndexIntermediate",(60,0,0)), ...])`.

- **Rings either side of a joint need room:** 0.85 cm from the middle for a finger 1.8 cm thick. At 0.55 cm the inside of the joint passed through itself at 60 degrees.
- **Move the whole cage in one `set_position`.** Fingers first and thumb after fails with *passes through itself*, because half the hand is still in the old place.
- Fingers that touch share weights and move together.
- **Aim the smoothed surface at the drawing, not the cage.** Subdivision pulls a finger 5 to 10 % inwards: measure after it and widen the rings.
- **Give the ball of the thumb rings of its own.** A crease of 67 degrees between two rings cracked in a fist, 47 did not.
- **Both gloves can share one picture:** lay the UVs, bake one, mirror it with `scale(-1,1,1)`, and only then give it the other side's weights.
- **Shade a glove with half bent fingers:** a clip `shade` with every knuckle at 45 degrees, `game_ready(..., ao_pose="shade:0")`, then `del("shade")`. Baked flat, the leather under a knuckle guard is black in every fist.
- **White slivers at the webs** of a mesh that reports `B=0` are no holes: strongly twisted quads are split along different diagonals. Finish the hand with `triangulate()`.

## 8. Eyes, Mouth, Expressions

- **The eyeball is a ball of its own**, and the lids turn about its centre. A lid moved by a straight morph cuts through the ball halfway.
- **Lid edges lie on the ball**, tenths of a millimetre off. A gap shows as a dark line.
- Rings run round the eye. Upper and lower lid have equally many points between the same two corners, or a blink leaves a hole.

```marmor
units("cm")
n = 24
def orb(x, z, r) = (x, -sqrt(max(0.02, r*r - x*x - z*z)), z)                      # a point on a ball round the eye's centre
def lid(w, h, r) = [orb(w*cos(2*pi*i/n), h*sin(2*pi*i/n)*(0.6 + 0.4*abs(sin(2*pi*i/n))) + 0.054*w*cos(2*pi*i/n), r) for i in range(n)]
def face(w, up, low, y) = [(w*cos(2*pi*i/n), y + 0.06*w*w*cos(2*pi*i/n)*cos(2*pi*i/n), max(0, sin(2*pi*i/n))*up + min(0, sin(2*pi*i/n))*low) for i in range(n)]
_rings = sheet([lid(1.1,0.44,1.25), lid(1.14,0.47,1.31), lid(1.22,0.62,1.34), face(1.38,1,0.85,-1.12), face(1.65,1.35,1.2,-1.24), face(2.1,1.85,1.65,-1.5), face(2.6,2.3,2.2,-1.25)], t=0.03, closed=true)
def rig(p) = p | armature(bones=[("Head",(0,3,-6),(0,3,6)), ("LeftEye",(0,0,0),(0,-1.2,0),"Head"), ("LidUpper",(0,0,0),(0,-1.3,0.3),"Head"), ("LidLower",(0,0,0),(0,-1.3,-0.3),"Head")], weights="none")
lids = _rings | subsurf(1) | smooth() | mat("skin", color="#C98F72", roughness=0.55)
  | attr("s", expr="sqrt(max(0, 1 - x*x))") | attr("g", expr="1.2*s*(0.6 + 0.4*s)/sqrt(max(0.3, 1.56 - x*x))*clamp((1.6 - sqrt(x*x + 1.5*z*z))/0.6, 0, 1)")
  | vgroup("LidUpper", expr="g*clamp(1000*(z - 0.054*x), 0, 1)") | vgroup("LidLower", expr="g - LidUpper") | vgroup("Head", expr="1 - g") | rig()
eyeball = sphere(1.2) | rot(90, 0, 0) | smooth() | mat("sclera", color="#EDE8E2", roughness=0.15) | mat("iris", color="#4E7A8C", roughness=0.15, faces="in_sphere((0,-1.2,0),0.62)") | mat("pupil", color="#15110F", roughness=0.1, faces="in_sphere((0,-1.2,0),0.27)")
  | vgroup("LeftEye") | rig()
```

Shut is `pose([("LidUpper",(36,0,0)), ("LidLower",(-5,0,0))])`, 0.12 mm clear of the ball. The corners weigh 0: if they move, the cheek tears along.

- **Always look at the lid half shut and shut,** from the side as well. Lift it until it clears the ball in all three positions.
- **Weights so that both edges meet:** calculate for each point of the edge how far it has to turn, and take that share of the bone's full angle. A plain ramp leaves a slit in the middle or lets the lids cross at the corners.
- Animals (large dark eyes, lids in fur, a mouth for eating): `marmor-organic`, section 8.

- **Mouth:** closed rings on the inner edge of the lips, on the red border and outside it, evenly spaced and close together in the corners. Behind them a bag that closes the inside; teeth and tongue as parts. One more line runs from the wing of the nose round the corner of the mouth, where a smile folds. Model the mouth slightly open, or `heat` ties the lips together.
- **Speech, blinks and expressions** are shape keys, moved by clips: the skill `marmor-faces` has a talking head to copy, the names that face tracking reads, and the timing. MetaHumans keep their 669 shapes only on the first level.

## 9. Robots: Rigid Parts, One Skeleton

Nothing bends, so each part has one bone with weight 1, and the pin of the hinge is the pivot. As one skinned mesh the robot is one draw call; loose parts are one each.

```marmor
units("cm")
def side(s, y, z) = (s*20, y, z)
def rig(p) = p | armature(bones=[("root",(0,0,0),(0,0,20)), ("body",(0,0,66),(0,0,90),"root"), ("head",(0,-6,92),(0,-6,108),"body"),
  ("thigh_L",side(1,0,66),side(1,-8,36),"body"), ("shin_L",side(1,-8,36),side(1,4,8),"thigh_L"), ("foot_L",side(1,4,8),side(1,-10,2),"shin_L"),
  ("thigh_R",side(-1,0,66),side(-1,-8,36),"body"), ("shin_R",side(-1,-8,36),side(-1,4,8),"thigh_R"), ("foot_R",side(-1,4,8),side(-1,-10,2),"shin_R")], weights="none")
def pin(r, w) = cyl(r, w, segs=24) | rotate(0, 90, 0)
def fork(r, w, t) = pin(r, t) | add(box(t, 1.6*r, r + 3) | move(0, 0, (r + 3)/2)) | move(w/2 + t/2, 0, 0) | mirror(x) | add(box(w + 2*t, 1.6*r, 2.4) | move(0, 0, r + 2.4))
_thigh = pin(5.5, 8) | cut(pin(3.1, 12)) | add(box(5, 7.5, 21) | move(0, 0, -14.1)) | add(fork(4, 5.8, 1.8) | move(0, 0, -31.05)) | cut(pin(1.7, 14) | move(0, 0, -31.05)) | bevel(sharp, 0.15, 1)
_shin = pin(3.9, 5.4) | add(box(3.6, 5, 22.1) | move(0, 0, -13.25)) | add(fork(2.8, 4.4, 1.4) | move(0, 0, -30.46)) | cut(pin(1.3, 14) | move(0, 0, -30.46)) | add(pin(1.6, 10.4)) | bevel(sharp, 0.09, 1)
_foot = pin(2.7, 4) | add(pin(1.2, 8.2)) | bevel(sharp, 0.15, 1) | add(box(3.4, 3.6, 5) | move(0, 0, -4)) | add(box(9, 22, 2.4) | bevel(vertical, 2.5, 3) | bevel("top_rim or bottom_rim", 0.3, 1) | move(0, -5, -6.8))
def grey(p) = p | smart_mat("blackened_steel", wear=0.25)
def red(p) = p | smart_mat("painted_steel", color="#C2502E", wear=0.25, dirt=0.3)
body = box(27, 32, 24) | bevel(vertical, 4, 3) | bevel("top_rim or bottom_rim", 1.2, 2) | cut(box(30, 9, 4.5) | move(0, 0, -9.75)) | move(0, 0, 78) | red() | vgroup("body") | rig()
axle = pin(3, 49) | add(pin(4.2, 1.6), at=[(25,0,0), (-25,0,0)]) | add(box(30, 9, 9)) | bevel("x>25.7 or x<-25.7", 0.4, 1) | move(0, 0, 66) | grey() | vgroup("body") | rig()
head = box(20, 14, 11) | bevel(all, 1.5, 2) | cut(cyl(3.6, 3, segs=24) | rotate(90, 0, 0) | move(0, -7, 0)) | add(cyl(4.5, 5, segs=24) | move(0, 2, -7.5)) | move(0, -8, 100) | red()
  | mat("lens", color="#9FE3F0", emissive="#4FC3DC", emissive_strength=1.5, faces="in_box((-3.4,-13.8,96.6),(3.4,-13.2,103.4))") | vgroup("head") | rig()
def leg(p, s, th, y, z) = p | rotate(th, 0, 0) | move(s*20, y, z)
thigh_L = _thigh | leg(1, -14.93, 0, 66) | red() | vgroup("thigh_L") | rig()
thigh_R = _thigh | leg(-1, -14.93, 0, 66) | red() | vgroup("thigh_R") | rig()
shin_L = _shin | leg(1, 23.2, -8, 36) | grey() | vgroup("shin_L") | rig()
shin_R = _shin | leg(-1, 23.2, -8, 36) | grey() | vgroup("shin_R") | rig()
foot_L = _foot | move(20, 4, 8) | grey() | vgroup("foot_L") | rig()
foot_R = _foot | move(-20, 4, 8) | grey() | vgroup("foot_R") | rig()
game_ready(target_tris=8000, texture_size=512, lods=[1.0, 0.4], cage=0.25, ao_distance=14, collision="convex_parts", name="walker")
```

- Drum, fork and pin, 0.2 cm of air. The pin belongs to the lower part, so it turns in the fork's hole.
- The beam stops short of the fork's end, and the drum is larger than half the beam's depth. Otherwise the knee is locked.

## 10. Levels and Limits

`game_ready` keeps one skeleton for all levels (the walker: 8,000 and 3,190 triangles, 9 bones). Set `target_tris` above the model's own count and the first level keeps its loops.

**What comes off or needs its own material becomes a group:**

```text
game_ready(target_tris=30000, texture_size=2048, name="hero", engine="unity",
  groups=[("head", ["head_*", "eye_*"], 2048, 0.35), ("helmet", ["helmet_*"], 1024), ("gear", ["strap_*", "pouch_*"], 1024)])
```

`hero_head_LOD0`, `hero_helmet_LOD0` and so on are meshes with their own textures on the one skeleton; the rest is `hero_LOD0`. Shape keys stay on the head, which keeps the file small. The numbers are the side of the textures and the share of the triangles. Name parts by piece from the start (`head_skull`, `helmet_visor`), then `*` finds them.

**Hair as cards:** two sheets of one part may not cross, so sort the cards into parts `head_hair_1`, `head_hair_2`, ... in which none do, all with the same `mat("hair", color_map="strands.png", alpha_mode="mask", double_sided=true)`. With `groups=` they come out as one mesh for each level, and lower levels drop whole cards. Put `("hair", ["head_hair_*"])` before the head's group: then a helmet can hide the hair, and brows and lashes stay on the face.

Below that count it bends the joints while it simplifies, so elbows and knees keep their edges: an arm of 90 triangles bent by 100 degrees kept 86 % of its volume, against 52 % when only the straight arm was looked at. **Write the clips before `game_ready`**; it looks at them as well. Then bend the lowest level by hand once: `arm_LOD2 | pose("LeftLowerArm", (0, 0, -100))`.

**Far levels fall apart from the small things first.** With one common budget the boots broke into pieces and the backpack floated above the back. Give each region (head, hands, boots, gear, body) its own number of triangles, as groups or as parts reduced one by one, and look at the lowest level large once. A list of parts by name forgets parts: compare its picture with the near level.

| Where | Triangles | Bones |
|---|---|---|
| VRChat on PC, "Excellent" / "Good" | 32,000 / 70,000 | 75 / 150 |
| VRChat on phones, same | 7,500 / 10,000 | 75 / 90 |
| Roblox, whole body | 10,742 (head 4,000, trunk 1,750, each limb 1,248) | 15 parts |
| MetaHuman body, four levels | 30,500 / 7,600 / 3,350 / 1,507 vertices | influences 8 / 8 / 8 / 4 |
| Unreal on phones | - | 75 per section |

## 11. A Hero in Several Files

One figure with a head, a suit, gloves, armour and gear is too much for one script, and often for one pair of hands. What worked on an astronaut of 130 parts:

1. **One file holds every shared number**: the bones, the radius and height where two areas meet (neck ring, wrist, waist), the triangle budget of each area. Nobody types such a number a second time. One short prelude holds the shared materials.
2. **A block-out of the whole figure in the first minutes**, laid over the front and side drawing. Wrong proportions cost nothing to fix now and everything later.
3. **One script for each area**, plus one that joins them. Keep a copy of the last version of every script that built, and assemble from those, so one half-finished edit does not stop everyone.
4. **A picture of drawing and model side by side** at the same scale, for every sheet, made by one command and looked at after every change.
5. **A quick build and a full one.** Sculpting and baking only in the full one; shape and poses are judged in the quick one, in seconds.
   For baked poses do not bake again for each picture: put every test pose into one file as a clip (`animate("sit", "LeftUpperLeg", turn=[(0,(0,0,0)), (1,(-90,0,0))])`), bake once, and look with `--view iso@sit:1`. Clips also show what `pose` refuses, such as cloth folding into itself.
6. **One check over the whole assembly**: triangles against the budget, leaks, parts without a bone, weights that do not add up to 1.
7. **Try the engine with the block-out**, not at the end: Unity's Humanoid mapping, height, one skeleton (`marmor-engines`, section 6).
8. **Show bare forms early**: the bare hand, the bald head, the body without gear. A wrong form is cheap to change until it carries details.

**Build every hidden part that can become visible**: a head inside a helmet that comes off needs its neck, ears and hair, and the helmet its lining.

## 12. Before You Hand Over

1. **`features(body)`**: quads near 100 %, 0 slivers. `WT=ok NM=0` for every part and level.
2. **Size**: `bbox` starts at z = 0, the height is as ordered, the middle at x = 0.
3. **The range test.** Add `test = body | pose([("LeftLowerLeg",(100,0,0))]) | move(200,0,0)` to a copy. `pose` refuses a result that passes through itself, so raise the angle until it does and note the last good one. In a deep squat skin does meet skin: `pose(..., contact=true)` lets it, for the look of it. Every joint, then a stride, a squat, both arms up.
4. **Look at the bent joints** from the side and from below (`marmor render --eye --look`). Flat elbow, sharp fold, dent in the shoulder: section 4.
5. **`clearance(a, b)`** on posed copies of cloth and skin, or of two robot parts: more than 0 in every pose.
6. **The report line**: silhouette match 99 % or more, "skeleton of n bones, shared by all levels".
7. Bone names against the table; a `RIG.md` with parents, the safe range of each joint and what each bone moves.

| You see | Cause | Fix |
|---|---|---|
| The other leg moves along | Weights jumped the gap | Legs further apart, or `vgroup` by hand |
| Long spikes from the feet | Vertices without weight | `vgroup_normalize()`, read the `vgroup:` counts |
| Arms hang wrong after retargeting | Rest pose differs from the target's | Bring both to a T-pose |
| `pose` refuses a full fist or a deep squat | Skin touches skin there | Normal for flesh; test up to that angle |

**Clips:** idle, walk, breath and tails are written in the script with `animate`: the `marmor-animation` skill has tested ones to copy, `marmor-faces` those for the face.

**What Marmor does not do:** solve IK, constraints, shapes driven by a joint, motion capture, `.fbx`. Bones, weights, clips and shape keys go out in `.glb`, or in `.blend`, from which Blender writes the `.fbx` for Mixamo and Unity Humanoid.

## Sources

[Body segments, Drillis and Contini](https://www.openlab.psu.edu/tools/proportionality-constants/) · [Heads, Loomis](https://archive.org/details/livros-andrew-loomis) · [Joint ranges, CDC](https://archive.cdc.gov/www_cdc_gov/ncbddd/jointrom/index.html) · [VRM humanoid](https://github.com/vrm-c/vrm-specification/blob/master/specification/VRMC_vrm-1.0/humanoid.md) and [T-pose](https://github.com/vrm-c/vrm-specification/blob/master/specification/VRMC_vrm-1.0/tpose.md) · [Unity humanoid](https://docs.unity.com/en-us/engine/current/manual/assets-and-media/asset-types/models/creating-dccassets/using-humanoid-chars) · [Godot humanoid](https://docs.godotengine.org/en/stable/classes/class_skeletonprofilehumanoid.html) · [Unreal skinning limits](https://dev.epicgames.com/documentation/unreal-engine/skeletal-mesh-rendering-paths-in-unreal-engine) · [MetaHuman levels](https://dev.epicgames.com/documentation/en-us/metahuman/platform-support-and-lod-specifications-for-metahumans) · [Mannequin bone names](https://github.com/poly-hammer/BlenderTools) · [Mixamo](https://helpx.adobe.com/creative-cloud/help/mixamo-rigging-animation.html) · [Roblox characters](https://create.roblox.com/docs/art/characters/specifications) · [VRChat ranks](https://creators.vrchat.com/avatars/avatar-performance-ranking-system) · [ARKit shapes](https://developer.apple.com/documentation/arkit/arfaceanchor/blendshapelocation) · [Face loops, Reallusion](https://wiki.reallusion.com/Content_Dev:CC_Face_Topology_Guide). Volume, range and twist figures: measured with Marmor.
