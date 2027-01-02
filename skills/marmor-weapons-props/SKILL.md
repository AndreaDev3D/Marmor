---
name: marmor-weapons-props
description: Weapons and hand-held props for games and film - first-person view models, melee weapons, tools, lamps, gadgets - with real sizes, a grip that fits a hand, separate moving parts with pivots and travel, attachment points (sockets), texel density and triangles for things held close to the camera, wear where hands and metal touch, and hero against background versions. For props only, nothing about how real weapons work. Use when the user asks for a gun, pistol, rifle, sword, axe, knife, shield, tool, torch, lantern, radio or other item in the player's hands, an FPS weapon, a pickup, a hero prop, sockets or attachments, or says a prop looks too big, too clean, blurry up close or wrong in the hand.
---

# Weapons and Hand-Held Props in Marmor

These are models to look at and to animate. This skill holds outside sizes, looks and game parts; it does not explain how real weapons are built or work, and you do not need that for a good prop. Detail and edges are in `marmor-hard-surface`, joints and export in `marmor-game-assets`, paint in `marmor-texturing`.

## 1. Four Questions First

1. **Who looks at it, from where?** In the player's hands, less than an arm away; in another player's hands across a room; on a shelf. The answer changes the triangles by a factor of ten and more.
2. **What moves,** and does the player see into the opening it leaves?
3. **What gets attached** to it, and what is it attached to?
4. **Which hand,** or both? Which side faces the camera?

A first-person weapon is mostly seen **from behind, above and one side**. The back of the slide, the rear sight and the hand's side fill the screen; the front end and the far side get a glance. Set the preview camera there before you judge anything:

```text
marmor render --scene --eye -120,350,190 --look 0,-300,20 --fov 50 --out held.png sidearm.marmor      # in the script's units, here mm
```

## 2. Real Sizes

The eye knows hands and everyday things. A prop a little too large looks like a toy, whatever its textures.

| Thing | Size (mm) |
|---|---|
| Hand, length x breadth (middle of men / women) | 188 x 86 / 177 x 80 |
| Handle for a firm grip, across | 32 to 51 |
| Handle for fine work (pen, screwdriver for a watch) | 6 to 13 |
| Two-handled tool, closed / open | from 51 / up to 89 |
| Length of a handle | longer than the hand is broad, 100 to 150 |
| Battery cells AA / D / 18650 | 14.5 x 50.5 / 34.2 x 61.5 / 18 x 65 |
| Drink can, 12 oz | 66 x 123 |
| Baseball bat, the most allowed | 66 across, 1,067 long |
| Longsword / its blade / its grip | 1,000 to 1,400 / 800 to 1,100 / 200 to 300 |
| Small hatchet | 350 long |
| Full-size service pistol, outside | 202 long, 34 wide |
| Carbine, stock in / out | 756 / 838 long |

**Start from what is inside or around it.** A torch is as thick as its cells plus a wall. A holster, a box, a pocket follow from the thing they hold. Then check with a hand:

```marmor
units("mm")
# Torch for two D cells (34.2 x 61.5 each): the cells give the barrel, the hand checks it. Built upright, lens up, then laid along -Y
def lay(p) = p | rot(90, 0, 0)
def black(p) = p | mat("anodised", color="#2C3034", metallic=0.6, roughness=0.45)
R = 34.2 / 2 + 2.6                                       # 39.4 across: a power grip wants 32 to 51
_body = cyl(R, 150, segs=40, z0=-80) | bevel("sharp", 0.8, 2) | cut(cyl(R + 5, 2.4, segs=40) | cut(cyl(R - 0.9, 9, segs=40)), at=[(0, 0, -58 + 9*i) for i in range(12)])
barrel = _body | cut(box(17, 14, 23, at=(0, R + 1.3, 56))) | lay() | black()
button = box(15.6, 4.6, 21.6, at=(0, R - 1.6, 56)) | bevel(all, 2, 3) | lay() | mat("rubber", color="#B4482E", roughness=0.85) | joint("barrel", "prismatic", axis="z", limits=(-1.5, 0), pivot=(0, -56, R))
tail = revolve([(0, -96), (15, -96), (17, -94), (R + 0.6, -92), (R + 0.6, -80), (0, -80)], segs=40) | cut(cyl(3, 60, segs=16, axis=x, at=(0, 0, -89))) | lay() | black()
head = revolve([(R - 2, 70), (R + 1, 70), (R + 1, 78), (29, 96), (30, 98), (30, 118), (29, 119.5), (27, 119.5), (27, 114), (25, 114), (6, 92), (0, 92), (0, 78), (R - 2, 78)], segs=48)
  | cut(cyl(2.4, 40, segs=12, z0=99), at=[(31*cos(2*pi*i/16), 31*sin(2*pi*i/16), 0) for i in range(16)]) | lay() | black() | joint("barrel", "revolute", axis="y", limits=(0, 90), pivot=(0, -70, 0))
led = cyl(4, 3, segs=24, z0=92) | bevel(top_rim, 1, 2) | lay() | mat("led", color="#FFF6DC", emissive="#FFE9B0", emissive_strength=3) | joint("head", "fixed")
lens = cyl(26.9, 2, segs=48, z0=114) | lay() | mat("glass", color="#DDE7EA", alpha=0.25, roughness=0.05) | joint("head", "fixed")
# a hand 86 wide and 188 long to try the size; rename it to _hand before the export
def finger(y0) = tube([(29.7*cos(rad(15*i - 130)), y0, 29.7*sin(rad(15*i - 130))) for i in range(14)], r=9.8, segs=12, cap="round")
_palm = box(24, 84, 62, at=(-31.9, 20, -6)) | bevel(all, 9, 3)
hand = finger(-11) | add(finger(9.7)) | add(finger(30.4)) | add(finger(51)) | add(_palm) | add(tube([(-34, -8, 12), (-27, -30, 24), (-4, -52, 29.5)], r=10, segs=12, cap="round")) | mat("dummy", color="#D9A06B")
```

8,800 triangles with the hand. The hand dummy shows at once whether the grip is long enough and whether the thumb reaches the button. Use it for every handle: change the radius of the fingers' path (`grip radius + finger radius`) and keep the breadth.

- **An oval handle** tells the hand where the blade points, so tools with an edge have one (the hatchet below is a third narrower than deep). A round one is for things that may turn.
- **Openings:** the dummy's finger is 20 mm thick. A guard or a loop needs more than that, or the animated hand cuts through it.

## 3. Parts, Pivots and Travel

Everything the hands do in an animation is a part of its own, modelled **at rest**, with a joint that says how far it goes. The animator should not have to guess.

| Part | Joint | Pivot | Test |
|---|---|---|---|
| Slide, bolt, charging handle | `prismatic` along the body | On its own middle line | At full travel it still covers or holds; nothing behind it |
| Trigger, switch, lever | `revolute` x | The pin | At full travel, inside its slot |
| Magazine, battery, cartridge of a gadget | `prismatic` along the grip's lean | Top of the well | Out by its whole length before it turns |
| Lid, dust cover, visor | `revolute` | Hinge line | Just open and fully open |
| Handle of a lantern or bucket | `revolute` | Line through both ears | Down on both sides |
| Focus ring, dial | `revolute` along its own axis | Its middle | |

**Attachment points.** Games hang things on named places: the hand on the grip, the flash on the muzzle, a sight on the rail. In Unreal these are sockets, in Unity empty child objects; each has a place and a direction. Write `socket("muzzle", at=(x, y, z), facing="front", part="frame")`: an empty node that costs nothing to draw and moves with its part. Put it on the part that carries the thing: a sight mounted on the slide belongs to the slide, the flash to the barrel, which stays. Then look: `--view right+rig` draws every socket as an arrow with its name.

| Socket | Where exactly | Faces |
|---|---|---|
| `muzzle` | Middle of the bore, on the front face, not inside | Front |
| `eject` | Middle of the ejection port, on the outer skin | Right, a little up and back: `(1, 0.3, 0.4)` |
| `rail` | On top of the rail, in the middle of its length, on the centre line | Front |
| `grip_L` | Where the palm of the second hand closes | As the fingers point |
| `light`, `laser` | On the lens | Front |
| `mag` | Top of the well, on the magazine's own line | Along the well |

Attachments are parts of their own, made around the origin, their foot at z = 0 and facing front. `sight = ... | attach("rail")` mounts one in the scene, and every sight built that way fits every weapon with a `rail`.

**Origin of the whole prop:** where the palm closes on the grip, front to -Y. Then the item lands in the hand socket without an offset, and swaps with every other item.

```marmor
units("mm")
# A made-up energy sidearm, 186 long, 29 wide. Front to -Y, origin in the grip where the palm closes
def side(p, w) = extrude2d(p, -w/2, w/2) | rot(90, 0, 0) | rot(0, 0, 90)      # a (y, z) outline, w wide
def dark(p) = p | mat("polymer", color="#2F3439", roughness=0.7)
def metal(p) = p | mat("metal", color="#8A9298", metallic=0.85, roughness=0.35)
def lean(p) = p | rot(15, 0, 0)                         # the grip leans back 15 degrees
frame = side([(-118, 22), (-58, 20), (-56, -4), (-50, -9), (-14, -9), (30, 0), (52, 24), (62, 28), (62, 34), (-118, 34)], 25) | bevel("sharp", 1.5, 2)
  | add(lean(box(29, 50, 118, at=(0, 0, -29)) | bevel(vertical, 8, 3))) | cut(box(80, 300, 60, at=(0, 0, 64))) | cut(side([(-50, 17), (-50, 0), (-46, -4), (-24, -4), (-19, 2), (-19, 17)], 60))
  | cut(box(8, 20, 14, at=(0, -33, 24))) | cut(lean(box(20.6, 36.6, 100, at=(0, 0, -44)))) | add(cyl(7.5, 80, segs=32, axis=y, at=(0, -80, 46))) | add(box(18, 30, 21.5, at=(0, -33, 42.75))) | cut(cyl(5, 20, segs=32, axis=y, at=(0, -118, 46))) | dark()
slide = box(27, 186, 23.7, at=(0, -29, 46.15)) | bevel("boundary(top) and not (boundary(front) or boundary(back))", 4, 2) | cut(box(20, 164, 20, at=(0, -30, 44))) | cut(cyl(8.5, 40, segs=32, axis=y, at=(0, -120, 46)))
  | cut(box(20, 34, 12, at=(14, -33, 48))) | cut(box(2, 2.4, 14), at=[(13.5*cos(pi*i), 30 + 2.2*i, 46) for i in range(14)]) | add(box(3, 6, 5, z0=58) | move(0, -114, 0)) | add(box(18, 6, 5, z0=58) | cut(box(4, 9, 8, at=(0, 0, 63))) | move(0, 54, 0))
  | metal() | joint("frame", "prismatic", axis="y", limits=(0, 25), pivot=(0, 0, 46))
trigger = side([(-38, 28), (-28, 28), (-29, 10), (-33, -1), (-37, -2), (-36, 9)], 7) | bevel(all, 1, 2) | metal() | joint("frame", "revolute", axis="x", limits=(0, 15), pivot=(0, -33, 24))
cell = lean(box(20, 36, 92, at=(0, 0, -44)) | add(box(30, 52, 8, at=(0, 0, -92.5)) | bevel(vertical, 8, 3))) | mat("cell", color="#C77A2C", roughness=0.5) | joint("frame", "prismatic", axis=(0, -0.259, 0.966), limits=(-110, 0), pivot=(0, 0, 0))
# places where the game attaches things: empty nodes, seen with --view right+rig
socket("muzzle", at=(0, -118, 46), part="frame")
socket("eject", at=(13.5, -33, 48), facing=(1, 0.3, 0.4), part="frame")
socket("light", at=(0, -90, 20), facing="front", part="frame")
_back = slide | move(0, 25, 0)
_pulled = trigger | move(0, 33, -24) | rot(15, 0, 0) | move(0, -33, 24)
clearance(_back, frame)
clearance(_pulled, frame)
```

- **The hole tells the truth.** When a slide goes back, the player looks at what was under it. Model that floor and those walls, dark and simple, and nothing deeper.
- **Leave 0.3 mm between sliding parts.** Flush faces flicker as soon as they move. `clearance` says `CONTACT` for parts that touch and `INTERSECTING` only for those that share room.
- **Limits set by eye are wrong.** On a tool with nine joints six had the wrong sign or let a corner sweep through its base. `clearance_sweep("lever")` turns the part through its whole range and names the angles where it touches or cuts another part.
- **A grip comes from a table:** height, front, back, half width, squareness, one row per station, lofted. The same table grown by 2 mm, less itself shrunk, cut to an outline from the side, is a rubber pad that lies perfectly on the grip. Arms, forks and handles that change section on the way are easiest the same way, as a `polyhedron` of rings from a small script.
- **Same axis, same part.** Mirror both sides of a lever into one part if they move together.

**Try it on the figure before the last bake.** A grip that measures right can still be out of reach. With sockets on both sides a small script finds the pose, and the picture shows the rest. Done for a two-handed tool and for a rider on a hover quad, with a figure of 1.85 m:

- **Unknowns:** the angles of back, shoulders, arms and hands, each inside a comfortable range, plus place and lean of the tool. For a rider the machine stands still, and hips and legs join in.
- **Conditions:** the trigger hand equals its socket in place **and** direction. The second fist needs the place and the line of the bar only; it may roll round it. Boots: middle of the sole on the pad, sole level.
- **A little weight pulls every angle to its resting value,** or arms come out straight and the back twisted. For the rider it was not enough: a lower limit for the lean of the back brought the elbows from 15 to 51 degrees.
- `scipy.optimize.least_squares` with bounds and a dozen different starts, the lowest error wins. Write the angles out as `pose()` or as a clip, and hand them to the animator with the model.
- **What to look at:** index finger beside the trigger, thumb round the grip, wrist clear of the stock, tank clear of the knees, backpack clear of the rack. Reach from shoulder to fist was 61 cm on that figure; a carry handle further away needs a turn of the back.
- **Aiming a rifle across the body:** muzzle 62 degrees to the side and 7 down, grip 38 cm in front of the spine and 23 cm below the shoulders, chest turned a quarter of the way after it. The palm lies flat under the fore-end; the fingers bend once at the edge (first joint 40 to 60 degrees), then stand nearly straight up the far side (20 and 10), because the fore-end is wider than the hand can close round. Feet 85 cm apart, toes turned out by 40, hips 17 cm lower. Give leaning to the side four times the weight of the other angles, or the figure tips after the muzzle.
- **A pistol in both hands:** grip at arm's length (65 cm), 5 cm above the shoulders, hips turned 22 degrees away from the line of fire. The second hand sits 3 cm to the left, 5 in front and 5 below the first, palm facing right and a little up, its fingers over those of the first hand, its thumb under the other thumb, both thumbs forward.
- **Never set fingers by eye. Close the real glove on the real weapon.** Angles that looked fine from the front had the little finger 3.8 cm inside the fore-end, and the trigger finger 3 cm under the trigger. What worked:
  1. Turn the weapon into a grid of signed distances (1.5 mm cells). Count crossings with their direction, so parts that overlap are one solid.
  2. Skin the glove with its own weights, in the axes of the weapon. Unknowns: place and turn of the hand, three bends and one spread for each finger, two angles for each thumb joint.
  3. Ask for: nothing deeper than 1 mm, finger pads and palm on the surface, neighbouring fingers bent alike, the index pad on the front of the trigger at half its height, the thumb on the other side of the grip.
  4. Start from 18 slightly different hands and keep the best: a single start ends with a thumb on the wrong side or one finger folded away.
  5. For a second hand, add the finished first hand (sleeve end closed) to the grid.
  6. Then let the arms reach for the two hand places. The bends stay as they are.
  Good is: deepest point under 4 mm, pads within 3 mm of the surface.
- **Then look from both sides, from the muzzle and from below.** Count the fingers in the picture: a finger that is missing is inside the weapon.
- **Twist belongs in the hand, not in the elbow.** Allow the lower arm 40 degrees about its own axis and give the hand the rest; a cuff on a bone of its own hides it.
- **Try poses on a light copy:** only LOD0, all pictures at 512 px. Ours went from 320 to 21 MB, and a trial from minutes to 12 seconds. Take the full file for the last picture only.

## 4. First Person: Pixels and Triangles

**Texture.** At 1080p and 60 degrees from top to bottom, one centimetre covers `9.35 / distance in metres` pixels: 23 at 0.4 m, 62 at 0.15 m, where a rear sight sits while aiming; twice that at 4K. Artists of big shooters aim for **120 to 170 px per cm**, enough for 4K at the eye. What a 4096 px set gives in Marmor (one set for everything, measured): the sidearm above 96 px per cm, 48 at 2048 px. To get more where it counts:

- `focus=["slide"], focus_scale=2` gives chosen parts more pixels. Hidden and inner faces can live with half, things seen for a moment with a third.
- **A long weapon does not fit a square.** Use two sets (body; stock and attachments) before you go to 8192.
- One weapon per texture set is also what fast shooters with simple art do.

**Triangles.** One weapon artist names 30,000 as the limit for a first-person weapon and aims for 20,000; attachments come on top. Scopes eat triangles because they are round: on sniper rifles two thirds to three quarters of the whole. Spend them in this order: outline against the sky (muzzle, rear sight, ring sights), round openings close to the eye, then bevels. How many sides a circle needs is a table in `marmor-topology`.

**The third-person version** is another model: one part, a fraction of the triangles, a quarter of the texture. The engine needs it for shadows and other players as well: Unreal draws first-person meshes with their own angle of view, shrunk towards the camera, and they cast no shadow on the world. So a wall never cuts the gun, but a mesh seen from any other camera looks squeezed. Deliver both.

## 5. Shape Before Detail

- **Squint test:** fill the outline with black (`render --mode mask`). Can you still tell what it is, and which end is dangerous? If not, no detail will help. Exaggerate one feature (long muzzle, big cell, bent grip) instead of adding ten.
- **Rest for the eye:** detail gathers at joints, controls and the places of the hands; the long faces stay calm.
- **Three materials** read at a glance: body, metal, one accent colour. The accent marks what the player handles (cell, safety, button).
- **Seams between shells:** a dark line 1 to 1.5 mm wide, cut in, not painted. Narrower ones vanish at arm's length.
- **A slotted muzzle or a vent** needs a dark core behind the slots, or you look through the whole prop.
- **Edges:** blades are not infinitely thin. End them in a narrow face, 1 mm on the hatchet below; it catches the light, bakes cleanly and survives the first level switch.
- **A grip with a knurl:** draw it, do not wrap it. A stripe pattern collapses to vertical lines where the grip is flat or leans. Two families of slanting strokes, measured along the surface from the middle of the back (`paint(..., stroke=, snap=true, height=-0.02)`), stay square everywhere. One layer takes 2,000 points, so split it.
- **A rounded button** with a soft rim is a `loft` of the same rounded rectangle at three depths, each a little smaller. A bevel on it gets clamped to nothing by the short edges of the round corners.
- **Holes cut each other unseen.** The square drive of a socket broke through the groove outside and left four slits of 1 mm; the part stayed watertight, only `g=` rose. Compare half the diagonal of a hole with the smallest radius around it.
- **Depths of cutters differ.** Two screw holes made with cylinders of one length end in one plane, and where they share it they flicker, even inside. Lint names the pair.
- **Take the size from the hand, not from the scale bar of a sheet.** A bar on a drawing gave a pickaxe a handle no glove closes on. Fix the grip first (7 x 5.5 cm for a thick glove), work out the length from it, keep it as one number and scale every part by it at the end.
- **A sight is an opening, not a surface.** Bore the tube through; the glass is thin (`alpha=0.12`), stays out of the lower levels and casts no shadow. Seen from the eye the front rim limits the view: radius / (eye to rear glass + length of the tube). Widen the bore to the front, bring the eye to 6 to 9 cm, and only then zoom.

## 6. Wear Where Hands and Metal Touch

Even wear everywhere looks like a filter. Ask what touches the thing, and how often:

| Place | What happens | In Marmor |
|---|---|---|
| Grip, handle, buttons | Darker and **smoother**, soft border | `paint(darker, roughness=0.35, stroke=[path of the hand], radius=, falloff=1)` |
| Where parts slide | Bright lines along the travel, coating gone | `paint(steel, metallic=0.9, stroke=[...], falloff=0.2)` |
| Outer corners, front end, base | Bare metal, small chips | `edge_wear(0.2 to 0.4)` |
| Cutting edge, striking face | Clean metal, fine scratches across | A piece of its own with `scratches` |
| Slots, under the guard, round screws | Dust and grease, never clean | `dirt(0.2 to 0.4)` |
| Muzzle, lamp cap | Soot, fading backwards | `paint(dark, mask="top" or a stroke, falloff=1)` |
| Rust in one place | A patch with a ragged border, where water stays | `paint("#8A4B2E", stroke=[...], radius=, mask="noise", amount=0.4)` |
| Small dark parts: screws, levers | Hardly anything, or they turn into confetti | `wear=0`, then `edge_wear(0.15, primer=false)` |
| Plastic: battery, caps, pads | Paler scuffs on the edges and warm dust, **no rust** | `hard_plastic`, not a dark metal, which turns into cloudy mirrors |

```marmor
units("mm")
# Hatchet, 350 long. Cutting edge to -Y, origin where the hand holds it
_wood = tube(spline([(0, 14, -178), (0, 0, -140), (0, 8, -60), (0, 0, 40), (0, 0, 172)], segs=6), r=17, segs=20, taper=[1.3, 1.0, 0.95, 0.95, 0.95]) | scale(0.65, 1, 1) | bevel("sharp", 3, 2)
handle = _wood | mat("ash", color="#C29A66", roughness=0.8) | paint("#8F6A40", mask="noise", amount=0.4, scale=14, stretch=(0, 0, 12), opacity=0.5)
  | paint("#5A3A1E", roughness=0.35, opacity=0.9, stroke=[(0, 8, -95), (0, 8, -30)], radius=60, falloff=1) | dirt(0.25)
# the head: a wedge seen from above, cut by its side outline; the eye has the shape of the handle
_head = extrude2d([(11, 34), (-11, 34), (-15, 14), (-15, -14), (-5, -56), (-0.5, -98), (0.5, -98), (5, -56), (15, -14), (15, 14)], 90, 190)
  | intersect(extrude2d([(34, 164), (34, 130), (16, 126), (-16, 126), (-56, 116), (-91, 98), (-95, 108), (-97.4, 120), (-98, 134), (-97, 148), (-94.6, 160), (-90, 174), (-40, 165)], -20, 20) | rot(90, 0, 0) | rot(0, 0, 90)) | bevel("sharp and y>-88", 1, 2) | cut(_wood)
_bit = _head | intersect(box(90, 60, 200, at=(0, -96, 140))) | mat("steel", color="#A9AFB4", metallic=0.9, roughness=0.3) | scratches(12, length=14)
head = _head | cut(box(90, 60, 200, at=(0, -96, 140))) | smart_mat("painted_steel", color="#9E2F26", wear=0.35, rust=0.05, dirt=0.25, scratches=0.3, scale=80) | add(_bit, material_mode="transfer")
bake(resolution=512)
```

- The bare edge and the painted head are two pieces joined with `material_mode="transfer"`: a sharp border no mask gives you.
- The dark zone on the handle is a stroke with a radius larger than the handle, so it goes round it.
- Judge wear from the distance of play, then once at arm's length. New, used and wrecked versions are the same script with other numbers.

### Handles, blades, print

- **Moulded grip:** one soft body with finger hollows pressed into it, not a stack of rings. Dust sits in the hollows.
- **Blade:** loft it from cross-sections (thick back, hollow side, fine edge), do not cut it from a plate. The edge is a brighter strip of its own.
- **Letters on a small display** are drawn as shapes or put on a part in `focus=`; a decal at normal texture size is mush.
- **Test paint on one small part first.** A bake of the whole thing for one colour costs minutes, the part costs seconds.

### Meat, bone, hide

- **Meat:** fine branching fat lines, bent by a second noise (`noise(x + 0.4*noise(...))`), hardly any relief in the fat. Wide pale bands with relief look like a cartoon. Roasted: dark, uneven crust, darkest at the edges, lighter where it was cut.
- **Bone:** the shaft straight and stiff, relief only at the joints; pores are small dark points, not a net.
- **Hide:** grey-brown leather, fur as cut-out cards along the border (`marmor-animals`).

### Things to pick up from nature

- **A bundle reads at once, a heap does not.** Four to six pieces, two cords with a knot, the ends not in line. Cord: `tube(..., closed=true)` with thin slanted stripes in the relief.
- **Show the other side of one piece:** bark with its pale inside on top, one plank turned. Without it a pile of bark looked like a loaf of bread.
- **Bark:** thin curved strips from a field, plates from `cells` stretched along the grain as real relief, not only as paint. Tear the ends with a rough `sdf_cut`. Moving the end faces outwards with noise makes them swell.
- **Boards:** grain lines and saw marks on the wide faces, rings on the ends, one knot, one chip in an end. Put the rings on `abs(nx)>0.6` and the lines on the rest.
- **Leaves you hold in the hand** are thin closed bodies, not cut-out cards: a grid with a fold along the middle, then `solidify`. Let the waves fade towards the tip, or the thin walls cut through each other.

### Rope, nets, sacks

- **Rope is three strands, not one tube.** Lay three thin tubes round the path, each turned by a third, one full turn on about 9 radii of the rope. `tube()` takes at most 256 points: split a longer rope into pieces, or write the strands as one `polyhedron`.
- **A coil never fits by hand.** Write the turns roughly, then push neighbours apart in radius and height (never along the angle, the rings would shrink) until all turns keep 2.2 radii between their centres.
- **A net** is two families of thin three-sided lines on one curved surface, one family a hair above the other. Give it a small texture of its own; it would eat the sheet of the big part.
- **Cloth with an inner side** (an open sack, a torn hose): make the inner skin by scaling towards the axis. A fixed offset crosses itself in every crease.
- **A torn edge** moves up and down along the cloth only as fast as the cloth itself runs there. Faster, it folds over and the mesh breaks.
- **A heap** (rock, sacks) is a few large pieces that carry it and many small ones in the gaps. Each piece rests on two or three others.

## 7. Hero or Background

A hero prop is picked up, turned and lit in close-up. A background prop fills a shelf. Decide per item, before you model.

| | Hero, in the hand | Pickup, on a table | Background |
|---|---|---|---|
| Triangles | 6,000 to 30,000 | 1,400 to 2,000 | About 300 |
| Texture | 2048 to 4096 px of its own | 1024 px | A place on a shared sheet (`marmor-environments`) |
| Moving parts | All that move | One, if used | None |
| Glass | See-through | See-through or painted | Painted |
| Openings, inside | Modelled as far as seen | Dark face | Dark paint |

The triangles are those of the recipes here and of the budgets above, a starting point and no engine's rule. For film the hero prop has no triangle limit; there the limit is the smallest detail in the closest shot.

```marmor
units("mm")
# Storm lantern, 250 high without its handle: the hero prop, and the same thing for a shelf at the back
def tin(p) = p | mat("tin", color="#5F6E5A", metallic=0.3, roughness=0.5)
def pair(p) = p | add(p | scale(1, -1, 1))
body = revolve([(0, 0), (58, 0), (62, 3), (64, 10), (64, 34), (60, 42), (34, 52), (30, 58), (30, 66), (0, 66)], segs=48) | add(cyl(14, 18, segs=24, z0=36) | bevel(top_rim, 2, 2) | move(44, 0, 0))
  | add(revolve([(0, 188), (38, 188), (40, 192), (40, 206), (44, 210), (44, 224), (30, 236), (12, 246), (10, 250), (0, 250)], segs=48))
  | add(pair(tube(spline([(0, 56, 24), (0, 84, 40), (0, 86, 130), (0, 78, 196), (0, 36, 212)], segs=6), r=9, segs=16) | add(cyl(3, 22, segs=16, axis=y, at=(0, 93, 150))))) | tin()
globe = revolve([(29, 67), (31, 70), (46, 106), (46, 130), (36, 175), (36, 187), (34, 187), (34, 175), (44, 129), (44, 107), (29, 71), (27, 67), (29, 67)], segs=48) | mat("glass", color="#DDE8E4", alpha=0.25, roughness=0.05)
burner = revolve([(0, 66), (22, 66), (22, 74), (12, 84), (0, 84)], segs=32) | add(box(16, 3, 8, z0=82)) | mat("brass", color="#A98645", metallic=0.9, roughness=0.4)
flame = revolve([(0, 90), (4, 92), (7, 101), (5, 112), (0, 126)], segs=16) | mat("flame", color="#FFD27A", emissive="#FFB347", emissive_strength=4)
_eyes = pair(cyl(7, 3, segs=20, axis=y, at=(0, 100, 150)))
bail = tube(spline([(0, 100, 155), (0, 98, 215), (0, 60, 278), (0, 0, 296), (0, -60, 278), (0, -98, 215), (0, -100, 155)], segs=5), r=2.2, segs=10) | add(_eyes) | cut(cyl(3.4, 300, segs=20, axis=y, at=(0, 0, 150)))
  | mat("steel", color="#9AA0A5", metallic=0.85, roughness=0.35) | joint("body", "revolute", axis="y", limits=(-100, 100), pivot=(0, 0, 150))
_down = bail | move(0, 0, -150) | rot(0, 100, 0) | move(0, 0, 150)
clearance(_down, body)
# the far version: one part, the outline only, glass painted instead of see-through
far = revolve([(0, 0), (64, 0), (64, 36), (30, 56), (46, 106), (46, 130), (36, 188), (44, 212), (44, 224), (10, 250), (0, 250)], segs=10) | add(box(12, 176, 14, at=(0, 0, 205))) | add(pair(box(12, 14, 180, at=(0, 84, 122)))) | add(box(12, 176, 14, at=(0, 0, 28)))
  | smooth(50) | tin() | mat("pane", color="#AEB4B0", roughness=0.2, faces="z>66 and z<180 and y>-60 and y<60") | move(240, 0, 0)
```

5,900 triangles against 290, five parts against one. From 5 m they are 50 pixels high at 1080p and the far one passes; in the hand it is useless. `lods=` in `game_ready` makes the steps between, but it cannot decide to paint the glass: build the far version by hand when a prop appears dozens of times.

A hand tool of 23,300 triangles held its outline at 11,800, 7,750 and 4,760. At a tenth (3,150) the socket had six sides and the edge between rubber and paint was torn. A coloured panel that lies sunk by more than `cage` disappears on the lower levels, because the case closes over it: keep it shallower, about 1.5 mm.

## 8. Before You Hand Over

- `size=` against the table or a real product; the hand dummy fits; dummies are renamed with `_` or deleted.
- Origin at the grip, front to -Y, nothing scaled afterwards.
- Every moving part has a joint with limits; `clearance` at rest and at full travel is CLEAR; no part floats at rest.
- Sockets sit where they should and point the right way: `--view right+rig`, and once in the pose of a clip, `right+rig@fire:0.05`.
- The bake line or the report gives the pixels per metre; `looks sharp from` is not farther than the player holds it.
- Pictures: held (from behind and above), both sides, the outline as a mask, one close-up of the worn places.
- Tell the user the list of parts, axes and travel, the sockets, and that a third-person version is or is not included.

## Sources

- Hands and handles: [hand survey of 2016, table 3](https://pmc.ncbi.nlm.nih.gov/articles/PMC9225906/table/tab3), [NIOSH 2004-164, hand tools](https://cdc.gov/niosh/docs/2004-164/pdfs/2004-164.pdf)
- Sizes: [cells](https://en.wikipedia.org/wiki/List_of_battery_sizes), [cans](https://en.wikipedia.org/wiki/Drink_can), [bat, rule 3.02](https://baseballrulesacademy.com/official-rules-tag/bat/), [longsword](https://www.wikiwand.com/en/articles/Longsword), [hatchet](https://www.gransforsbruk.com/en/p/wildlife-hatchet), [pistol](https://www.guns.com/firearms/p/glock-g17-gen5?i=29450), [carbine](https://handwiki.org/wiki/Engineering:M4_carbine)
- First person: [texel density of a weapon artist](https://80.lv/articles/breakdown-how-to-make-a-weapon-look-realistic-and-eye-catching), [triangles, weapon production](https://80.lv/articles/001agt-weapon-production-building-texturing-lighting/), [scopes](https://forums.polycount.com/discussion/comment/2317590), [one sheet per weapon](https://forums.polycount.com/discussion/228800/texel-density-and-number-of-uv-sets-on-a-model), [Unreal first-person rendering](https://dev.epicgames.com/documentation/en-us/unreal-engine/first-person-rendering), [Unreal sockets](https://dev.epicgames.com/documentation/en-us/unreal-engine/skeletal-mesh-sockets-in-unreal-engine)
- Triangle counts and pixels per cm of the recipes: measured with Marmor
