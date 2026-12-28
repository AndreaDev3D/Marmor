---
name: marmor-faces
description: Faces that blink, talk and show feelings, built with Marmor as shape keys (blend shapes, morph targets) - a mouth with a real inside, eyelids that follow the eyeball, ARKit, VRM and viseme names, jaw, smile, pucker and brow shapes, left and right halves, in-between and corrective shapes, lip sync timing, blinks, expressions, clips for games and film, and how each engine drives them. Use when a character, puppet, robot or animal has to talk, blink, smile, lip sync or react, when the user mentions blend shapes, visemes or face tracking, or when a face looks dead, tears at the mouth or the eye pokes through the lid.
---

# Faces: Blink, Talk, Feel

People look at the face first and longest, and forgive nothing there. The good news: **three things carry nine tenths of it.** Eyes that blink, a jaw that drops, brows that move. Build those well before you think about fifty shapes.

A face moves by **shape keys**: each stores where every point goes at full strength, and values from 0 to 1 blend them. Bones carry the head, the eyeballs and, on realistic faces, the lids and the jaw (`marmor-characters`, section 8).

Order: features at rest, cage with rings, inside of the mouth, one key at a time, extreme mixes, blink, then speech.

## 1. What the Mesh Needs

- **Rings round the mouth and round each eye.** Every ring follows the lips outwards. A mouth cut into a grid of squares tears at its corners.
- **A mouth is a bag, not a line.** The rings go over the lips and 3 to 5 cm back inside, closed at the end. Without it you see through the head when it speaks.
- **Model the mouth a hair open** (0.5 to 1 mm on a person). Closed lips that share points cannot part.
- **Separate parts:** eyeballs, lashes, brows, teeth, tongue. Each gets keys of the same names as the skin, and they move together. Upper teeth never move; lower teeth and tongue follow the jaw.
- 5 rings from the edge of the lips to the crease beside the nose are plenty for a game face, 8 to 10 for a close-up.

## 2. A Puppet That Says Hello

A whole face: one cage of rings round the mouth, turned lids, four mouth and brow keys, two clips. Copy it and change the profile lists.

```marmor
units("cm")
n = 32; S0 = sin(0.33); C0 = cos(0.33)
def on_head(x, y, z, push) = (7.4*x/sqrt(x*x + y*y + z*z), (8.6 + push)*y/sqrt(x*x + y*y + z*z), 9.8*z/sqrt(x*x + y*y + z*z))
def near(u, v, push) = on_head(u, -C0 - v*S0, -S0 + v*C0, push)      # u, v: right and up from the middle of the mouth
def far(t, a) = on_head(sin(t)*cos(a), -cos(t)*C0 - sin(t)*sin(a)*S0, -cos(t)*S0 + sin(t)*sin(a)*C0, 0)
# Rings from the end of the bag, over the lips, to the cheeks: half width, half height, how far out
_mouth = [(0.2, 0.05, -4.5), (0.28, 0.05, -2.5), (0.31, 0.028, -0.9), (0.32, 0.024, -0.1), (0.33, 0.05, 0.3), (0.345, 0.09, 0.3), (0.365, 0.12, 0.02), (0.42, 0.18, 0), (0.52, 0.32, 0), (0.7, 0.56, 0), (0.98, 0.9, 0)]
_back = [1.05, 1.35, 1.65, 1.95, 2.25, 2.55, 2.85]                    # the rest of the head, as angles from the mouth
pts = [near(w*cos(2*pi*i/n), h*sin(2*pi*i/n), p) for w, h, p in _mouth for i in range(n)] + [far(t, 2*pi*i/n) for t in _back for i in range(n)]
k = len(_mouth) + len(_back)
quads = [[j*n + i, (j + 1)*n + i, (j + 1)*n + (i + 1) % n, j*n + (i + 1) % n] for j in range(k - 1) for i in range(n)]
# How much each ring takes part: end of the bag, lips, cheeks, chin, back of the head
_jaw =   [0, 0.4, 0.85, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0.8, 0.5, 0.2, 0, 0]
_smile = [0, 0.3, 0.8, 1, 1, 1, 1, 1, 0.9, 0.7, 0.35, 0.1, 0, 0, 0, 0, 0, 0]
_round = [0, 0.4, 0.8, 1, 1, 1, 1, 0.95, 0.7, 0.35, 0.1, 0, 0, 0, 0, 0, 0, 0]
def turn(i) = 2*pi*(i % n)/n                                          # where on its ring a point sits; 0 and pi are the corners
head = polyhedron(pts, quads + [[i for i in range(n)], [k*n - 1 - i for i in range(n)]],
  tags=[("bag", [i for i in range(3*n)] + [(k - 1)*n])])
  | attr("jaw", expr="_jaw[index // n]*max(0, -sin(turn(index)))**0.8")
  | attr("corner", expr="_smile[index // n]*abs(cos(turn(index)))**3")
  | attr("lips", expr="_round[index // n]")
  | subsurf(1) | smooth() | mat("skin", color="#7FA65A", roughness=0.55) | mat("mouth", color="#7A2430", roughness=0.4, faces="tag:bag")
  | shape_key("jawOpen", offset="(0, jaw*(-0.049*(y - 2) - 0.309*(z + 1)), jaw*(0.309*(y - 2) - 0.049*(z + 1)))")
  | shape_key("mouthSmile", offset="(0.9*corner*clamp(x/2, -1, 1), 0.5*corner, 1.1*corner)")
  | shape_key("mouthPucker", offset="(-0.45*x*lips, -0.8*lips, 0.35*(z + 3.2)*lips)")
eyes = sphere(1.75) | rot(90, 0, 0) | smooth() | mat("white", color="#F2EFE8", roughness=0.12) | mat("pupil", color="#17130F", roughness=0.08, faces="in_sphere((0,-1.75,0),0.8)") | move(2.7, -6, 3.2) | mirror(x)
_lid = sphere(1.93, segs=32) | cut(sphere(1.8, segs=32)) | cut(box(5, 5, 4, at=(0, 0, -2)))
def place(p) = p | smooth(40) | move(2.7, -6, 3.2) | mirror(x) | mat("skin", color="#7FA65A", roughness=0.55)
lids = _lid | rotate(-30, 0, 0) | place()
  | shape_key("eyeBlink", offset="(0, -0.531*(y + 6) - 0.883*(z - 3.2), 0.883*(y + 6) - 0.531*(z - 3.2))")
  | shape_key("eyeBlinkMid", offset="(0, 0.122*(y + 6) - 0.074*(z - 3.2), 0.074*(y + 6) + 0.122*(z - 3.2))")
lids_low = _lid | rotate(213, 0, 0) | cut(box(5, 4, 5, at=(0, 2, 0))) | place()
brows = tube([(4.6, -6.6, 5.6), (3.9, -7.4, 6.2), (2.6, -7.8, 6.3), (1.3, -8, 5.9)], r=[0.2, 0.4, 0.45, 0.3], segs=10, cap="round") | smooth() | mirror(x) | mat("brow", color="#3C3A22", roughness=0.9)
  | shape_key("browInnerUp", offset="(0, 0, 1.1*clamp((4.2 - abs(x))/3, 0, 1))") | shape_key("mouthSmile", offset="(0, 0, 0.35)")
# "Hel-lo": jaw twice, lips round on the o, brows with the first syllable, a smile that stays
animate("hello", "jawOpen", shape=[(0, 0), (0.2, 0.5), (0.32, 0.2), (0.45, 0.55), (0.62, 0.15), (0.85, 0)], length=1.6)
animate("hello", "mouthSmile", shape=[(0, 0.1), (0.2, 0.45), (0.32, 0.3), (0.45, 0), (0.7, 0), (1, 0.7)])
animate("hello", "mouthPucker", shape=[(0.3, 0), (0.5, 0.6), (0.65, 0.9), (0.85, 0)])
animate("hello", "browInnerUp", shape=[(0, 0), (0.2, 1), (0.5, 0.4), (1, 0)])
animate("blink", "eyeBlink", shape=[(0, 0), (0.1, 1), (0.3, 0)], ease="linear")
animate("blink", "eyeBlinkMid", shape=[(0, 0), (0.025, 0.75), (0.05, 1), (0.075, 0.75), (0.1, 0), (0.15, 0.75), (0.2, 1), (0.25, 0.75), (0.3, 0)], ease="linear")
```

```bash
marmor render puppet.marmor --scene --out hello.gif --view front@hello --size 480
marmor render puppet.marmor --scene --out talk.gif --view iso+photo=16@hello --eye 14,-46,6 --look 0,-4,-1 --fov 26 --size 640x480
marmor render puppet.marmor --scene --out lids.png --view front+wire@blink:0.05 --size 900
```

`animate("hello", "jawOpen", shape=[(seconds, value), ...])` names the **key**, not the part: every part with a key of that name joins in, unless `part=` picks one. Here the brows rise a little with `mouthSmile`. **A brow made of one tube is for puppets.** On a person it looks like a caterpillar, as one solid cap looks like a helmet of hair: there both are many thin strips with a picture of strands on them. `--critique` warns that eyes and lids pass through the head: right for a ball in a socket.

## 3. Shapes That Do Not Look Like Stickers

| Shape | How it moves | What goes wrong |
|---|---|---|
| `jawOpen` | Turns about the hinge in front of the ear, 15 to 20 degrees. Chin goes down **and back** | Moved straight down it looks like a drawer |
| `mouthSmile` | Corners go up, out and back along the teeth; cheeks and lower lids follow | Only up: a clown. Only the lips: a mask |
| `mouthPucker` | Corners in, lips forwards and fuller | Only narrower: a beak |
| `browInnerUp` | Strongest over the nose, nothing at the temples | Moved evenly it says nothing |
| `eyeBlink` | The upper lid does nine tenths of the way, along the ball | Both lids meet in the middle: a doll |

- **Turn, written as an offset.** For an angle `a` about a hinge at `(y0, z0)`: `dy = (cos a - 1)*(y - y0) - sin a*(z - z0)`, `dz = sin a*(y - y0) + (cos a - 1)*(z - z0)`. For 18 degrees that is -0.049 and 0.309, as in `jawOpen` above.
- **First a mask, then the offset.** Write who moves as an attribute from 0 to 1 (`attr("jaw", expr=...)`) and multiply. The same offset with a poor mask looks torn.
- **Let the mask follow the rings, not x, y and z.** On the cage, `index // n` is the ring and `index % n` the place on it. A list says how much each ring takes part, the angle says which side of the mouth: `max(0, -sin(a))**0.8` for the lower lip, `abs(cos(a))**3` for the corners. All lip rings then move alike, the lip keeps its thickness, and the open mouth is round. Masks made of `z` and `x` gave a funnel with a stretched lip here.
- **Write the masks before `subsurf`**, where the rings can still be counted; they are smoothed along with the points.
- **A mask must arrive flat.** `abs(cos(a))**3` starts gently; plain `abs(x)` leaves a crease down the middle of the lips.
- **Left and right are halves of one shape** whose masks add up to 1, so that both together give the whole: `...*clamp(0.5 + x/1.2, 0, 1)` and `...*clamp(0.5 - x/1.2, 0, 1)`. Or copy and mirror: `shape_key("mouthSmileRight", mix=[("mouthSmileLeft", 1)]) | shape_key_mirror("mouthSmileRight")`. Left is the character's left, +X.
- **Shapes add up.** Set every pair to 1 and look: `face | shape_mix("jawOpen", 1, "mouthSmile", 1)`. Where the sum is ugly, make a corrective key that repairs that one mix, and give it the product of the two values.
- **Keys after `subsurf`**, when the offset is a formula: every new point gets its own true way. Keys made on the cage survive `subsurf` too, and are smoothed with it.

## 4. The Eyelid Problem

A shape key moves points on a straight line, but a lid runs on a ball. Halfway through the blink it cuts into the eye. The depth is `r*(1 - cos(a/2))`: with 62 degrees and a lid of 1.93 cm, 2.8 mm, and the lid clears the ball by only half a millimetre.

Three cures:

1. **An in-between key**, as in the recipe: it holds the way from the straight middle out to the true place on the ball, and its value is `4*v*(1 - v)` for a blink of `v`. Exact at 0, 0.5 and 1.
2. **A bone for each lid** at the eye's centre (`marmor-characters`, section 8). Always right, and the best choice for realistic faces that already have bones.
3. **Room:** when face tracking drives only `eyeBlinkLeft`, the lid's inside must stay at `r_eye/cos(a/2)` or more, or the lid closes in front of a slightly flattened eye.

The recipe for cure 1 with a lid that turns by `a`: the full key is the turn by `a`. The in-between key is the turn by `a/2`, minus half the full key.

## 5. Names That Programs Know

Free names work anywhere you write the code. These sets are read by finished tools:

**ARKit, 52 shapes** (phone face tracking, Live Link, most capture apps). Left and right are the character's own.

| Where | Names |
|---|---|
| Eyes, each `Left` and `Right` | `eyeBlink`, `eyeLookDown`, `eyeLookIn`, `eyeLookOut`, `eyeLookUp`, `eyeSquint`, `eyeWide` |
| Jaw | `jawOpen`, `jawForward`, `jawLeft`, `jawRight` |
| Mouth, one each | `mouthClose`, `mouthFunnel`, `mouthPucker`, `mouthLeft`, `mouthRight`, `mouthRollLower`, `mouthRollUpper`, `mouthShrugLower`, `mouthShrugUpper` |
| Mouth, each `Left` and `Right` | `mouthSmile`, `mouthFrown`, `mouthDimple`, `mouthStretch`, `mouthPress`, `mouthLowerDown`, `mouthUpperUp` |
| Brows | `browInnerUp`; `browDown`, `browOuterUp` each `Left` and `Right` |
| Cheeks, nose, tongue | `cheekPuff`; `cheekSquint`, `noseSneer` each `Left` and `Right`; `tongueOut` |

`mouthClose` is the odd one: lips closed **while the jaw is open**. Make it on top of `jawOpen`, and test it only together with it.

**VRM 1.0** (avatars): `happy`, `angry`, `sad`, `relaxed`, `surprised`, `aa`, `ih`, `ou`, `ee`, `oh`, `blink`, `blinkLeft`, `blinkRight`, `lookUp`, `lookDown`, `lookLeft`, `lookRight`, `neutral`. Any other name goes in as a custom expression.

**Do not model a set twice.** Build the ARKit pieces and mix the others from them: `shape_key("oh", mix=[("jawOpen", 0.4), ("mouthPucker", 0.6)])`.

**Start small.** `jawOpen`, `eyeBlinkLeft/Right`, `mouthSmileLeft/Right`, `mouthPucker`, `mouthClose`, `browInnerUp`, `browDownLeft/Right`: eleven keys make a character that talks and reacts.

## 6. Talking

Mouths do not spell. They go through few shapes, and most of each syllable is the jaw.

| Shape (Meta's 15 visemes) | Sounds | `jawOpen` | Lips |
|---|---|---|---|
| `sil` | silence | 0 | At rest |
| `PP` | p, b, m | 0 | **Shut**, pressed a little |
| `FF` | f, v | 0.1 | Lower lip in under the teeth |
| `TH` | th | 0.15 | Tongue between the teeth |
| `DD`, `nn` | t, d, n, l | 0.15 | Relaxed, tongue up |
| `kk` | k, g | 0.2 | Relaxed |
| `CH` | ch, j, sh | 0.15 | Pushed out, square |
| `SS` | s, z | 0.05 | Teeth nearly closed, corners back |
| `RR` | r | 0.15 | Slightly round |
| `aa` | c**a**r | 0.6 | Wide open |
| `E` | b**e**d | 0.35 | Corners back a little |
| `ih` | t**i**p | 0.25 | Corners back |
| `oh` | t**oe** | 0.4 | Round |
| `ou` | b**oo**k | 0.2 | Small, round, far forwards |

(The jaw values are starting points set by eye.)

- **Count the jaw, not the letters.** English runs at about 4 syllables a second, between 3 and 6: one drop of the jaw every 0.17 to 0.3 s. Set the `jawOpen` keys first, alone. If the sentence reads with the jaw only, the rest is polish.
- **Closed lips are sacred.** On p, b and m they must really touch, for 2 pictures (0.08 s) or longer, and then pop open. Blended over, "but" becomes "ut".
- **The mouth is early.** It starts to move 0.1 to 0.3 s before the voice is heard. Shift the whole clip 1 to 2 pictures ahead of the sound; late lips look dubbed.
- **Leave shapes out.** At speed, t, d, n, k and s disappear between the vowels. A mouth that hits every sound chatters.
- **Never back to closed between words.** The jaw rests at 0.05 to 0.15 until the breath.
- Loud is more jaw, not faster. Whispering is lips without jaw.
- The head nods on the stressed syllable, the brows rise with it or 0.1 s before. A talking face on a still head is a photograph with a hole.

## 7. Blinks, Gaze, Life

| | Numbers |
|---|---|
| How often | About 17 a minute at rest, 26 in conversation, 4 to 5 while reading |
| How long | 0.1 to 0.4 s; closing is nearly twice as fast as opening |
| In keys | Down in 0.07 to 0.1 s, no pause, up in 0.15 to 0.25 s, the last bit slowest |

- **Not like a clock:** 2, 5, 3, 7 seconds apart. In a loop of 6 s use two blinks, unevenly placed.
- **A blink hides a jump of the eyes.** Turn the head or change the thought: blink at that moment.
- **Eyes jump, they do not glide.** A look somewhere else takes 0.03 to 0.08 s, `ease="step"` or two keys, and the head follows later. Gliding eyes follow a moving thing, or belong to a zombie.
- The upper lid rides with the pupil: looking down, it comes down. Relaxed, it covers the top of the iris. White above the iris is fright.
- **Never quite symmetric.** One brow a little higher, one corner of the smile 0.03 s later: 10 % is enough.

## 8. Expressions

Which muscles move together, as face researchers list them, in ARKit names:

| Feeling | Shapes |
|---|---|
| Joy | `cheekSquint` + `mouthSmile` |
| Sadness | `browInnerUp` + `browDown` + `mouthFrown` |
| Surprise | `browInnerUp` + `browOuterUp` + `eyeWide` + `jawOpen` |
| Fear | as surprise, + `browDown`, `eyeSquint`, `mouthStretch` |
| Anger | `browDown` + `eyeWide` + `eyeSquint` + `mouthPress` |
| Disgust | `noseSneer` + `mouthFrown` + `mouthShrugLower` |

- **A smile lives in the cheeks and lower lids.** `mouthSmile` alone is polite at best.
- **Brows and eyes first, mouth 0.1 s later.** The reverse looks like an actor.
- A face goes into an expression in 0.2 to 0.5 s and leaves it more slowly. Surprise is the fastest, and does not stay.
- Speech wins over feeling at the lips: while talking, `mouthSmile` stays below 0.5, or p, b, m never close.

## 9. Into the Game

`game_ready()` joins the parts and keeps the keys on all levels; keys of the same name become one, and the clips go on working. `.glb` holds positions **and** normals of each key, USD `BlendShape`s, `.blend` shape keys.

- **Shade it with the mouth open:** `game_ready(..., ao_pose="hello:0.45")`, or `ao_pose="jawOpen:0.6"` when there is no clip. Baked with closed lips, the inside of the mouth is black and stays black when it opens. The model itself is not posed by it.
- **Few triangles hurt a mouth first.** `game_ready()` looks at every key at full while it simplifies, so no face turns over in one. Still look at the open mouth on every level, and give the head more triangles or a `lods` list that ends higher if the lips lose their curve.
- **Keep the face a part of its own**, cut at the neck or behind the ears, when the body is large: every key is stored for the whole part it is on, about 24 bytes for each vertex of the file. `game_ready(groups=[("head", ["head_*"], 2048)])` keeps it a mesh of its own on the body's skeleton.
- Many keys on a far level are wasted: at 5 m a face needs the jaw and the blink.
- **Look at blink and smile on every level.** On a hero head of 9,260 triangles the lids still closed at 2,250 and 1,276; at 294 they no longer did. Show such a level only where the head is less than about 25 pixels high.
- `extras.targetNames` in the `.glb` carries the names, which is what the engines below search for.

| Program | One shape by hand |
|---|---|
| three.js | `mesh.morphTargetInfluences[mesh.morphTargetDictionary["jawOpen"]] = 0.5`; clips by `AnimationMixer` |
| Godot | `face.set_blend_shape_value(face.find_blend_shape_by_name("jawOpen"), 0.5)`. A running clip overwrites it |
| Unity | `renderer.SetBlendShapeWeight(mesh.GetBlendShapeIndex("jawOpen"), w)`. Unity's own scale ends at 100; read the full value of an imported one with `mesh.GetBlendShapeFrameWeight(i, 0)` |
| Unreal | `SetMorphTarget("jawOpen", 0.5)` on the skeletal mesh. Reported to Epic (UE-275014; we could not check whether it is fixed): of a glTF clip that moves bones **and** shapes, only the bones arrive. Test one clip first; Blender and FBX are the way round |
| Roblox | Heads move by joints and need at least 17 face poses; shape keys are not read |

Only Blender (`.glb` and USD) was tried here; the rest is from documentation.

### A realistic painted head

Worked out on a hero head: skin 9,260 triangles, 35 keys, skin texture 2048. Order: measure the drawing in cm, net, outline from front and side, lids and mouth, keys with a crossing test, sculpt, paint, brows and lashes, bake.

- **Settle arguments with a measurement.** The width of a jaw was discussed by eye for rounds; measuring the ink line on the sheet took a minute.
- **Eye:** ball radius 1.7 cm, iris 0.62, pupil 0.31, a dark rim 0.07 wide round the iris. The upper lid covers the top of the iris, or the face stares. A thick dark line along the lid does more than the lashes.
- **Closed lid:** the upper one ends 0.035 cm below the edge of the lower one and 0.17 cm deep, less at the corners.
- **Upper teeth hang 0.3 to 0.4 cm below the edge of the lip,** or no teeth show in "ah". Shade them with the mouth open (`ao_pose=`): brightness of the teeth went from 47 to 81 of 255.
- **Limit every key** so that far points do not move at all, and test for crossing faces on the exported `.glb`, single keys and mixes.

| Skin layer (light skin) | Colour | Opacity |
|---|---|---|
| Base; light areas | `#EEBE9F`; `#F3D3B8` | 1; soft |
| Cheeks; nose and ears | `#CB6A54`; `#C76450` | 0.38 |
| Shade between brow, eye and nose | `#7E4838` | 0.5 |
| Beard: two soft layers, then grain (noise, scale 0.042 cm) | `#85776F`; `#3E3733` | 0.17 each; 0.5 |
| Lips, and the line between them | `#C97C69`, `#A0624F` | soft |
| Freckles; scratches 0.03 cm wide | `#B4654C`; `#A04E3C` | 0.12; 0.52 |

- **After sculpting every stroke needs `snap=true`.** Without it the paint stays under the raised skin and looks too weak, not missing. That is hard to notice.
- **Two overlapping strokes darken twice.** Split a face into halves with `faces="x>0"` and `faces="x<0"`.
- **Eight faces in one picture:** bake once, put the head into one file eight times in eight poses, and take all pictures from it.

## 10. Checks

1. **Every key alone at 1**, from the front and the side: `marmor render --view quad` on `face | shape_mix("jawOpen", 1)`.
2. **The nasty mixes at 1:** jaw + smile, jaw + pucker, smile + blink, jaw + `mouthClose`.
3. **Every key at 0.5**, the lids above all.
4. `+wire` on the open mouth: rings stay rings, no long thin quads in the corners.
5. The clip without sound, at real speed and small on the screen. You should be able to guess the word.
6. All levels after `game_ready()`: `front@hello:0.45` shows the same mouth.

| You see | Cause | Fix |
|---|---|---|
| Eye pokes through the lid halfway | Straight path across a ball | Section 4 |
| Open mouth is a funnel, lower lip stretched, corners torn | The mask was made of x and z | Rings and angles, section 3 |
| Crease down the middle of the lips | Mask made of `abs(x)` | Square it |
| Chin comes forwards when the mouth opens | Offset straight down | Turn about the hinge |
| Black mouth | Shadow baked with closed lips | `ao_pose=`, section 9 |
| Teeth come through the lips | They lack the key, or the smile goes back through them | Same key on the teeth; corners outwards |
| Face twitches at the end of the clip | A key has no value at 0 and at the end | First and last key for every shape |
| Looks dubbed | Mouth after the voice | Shift 1 to 2 pictures ahead |
| Dead stare | No blinks, eyes that glide | Section 7 |
| `animate` says the part has no such key | The key was made on another part, or muted | `inspect(part=...)` lists `attrs: ... (shape key)` |

## Sources

[ARKit shapes](https://developer.apple.com/documentation/arkit/arfaceanchor/blendshapelocation) · [Visemes, Meta](https://developers.meta.com/horizon/documentation/unity/audio-ovrlipsync-viseme-reference/) · [VRM expressions](https://github.com/vrm-c/vrm-specification/blob/master/specification/VRMC_vrm-1.0/expressions.md) · Blinks: [speed of the lid](https://pubmed.ncbi.nlm.nih.gov/18565090/), [phases](https://pmc.ncbi.nlm.nih.gov/articles/PMC4043155), [rates](https://en.wikipedia.org/wiki/Blinking) · [Mouth before voice](https://pmc.ncbi.nlm.nih.gov/articles/PMC2700967) · [Speech tempo](https://en.wikipedia.org/wiki/Speech_tempo) · [Lip sync advice, Pluralsight](https://www.pluralsight.com/blog/film-games/proven-tips-animating-believable-lip-sync) · [Muscles of feelings, FACS](https://en.wikipedia.org/wiki/Facial_Action_Coding_System) · Engines: [Unity](https://docs.unity3d.com/Manual/BlendShapes.html), [Godot](https://docs.godotengine.org/en/stable/classes/class_meshinstance3d.html), [Unreal report](https://issues.unrealengine.com/issue/UE-275014), [Roblox heads](https://create.roblox.com/docs/avatar/dynamic-heads/specifications). Lid depth and mask formulas: worked out and tested in Marmor. Advice without a source is a rule of thumb.
