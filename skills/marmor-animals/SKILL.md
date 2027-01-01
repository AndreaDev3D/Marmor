---
name: marmor-animals
description: Animals and creatures for games in Marmor that look alive - one body from which ears, tail, horns, hoofs, claws, fins, gills and back plates grow instead of being added, fur as sculpted locks, wet or scaly skin, eyelids that close, a mouth with gums, teeth and tongue that opens, levels of detail and colour versions. Use when the user asks for an animal, monster, fish, insect or alien creature, for fur, or when ears or horns look stuck on, the coat looks smooth, the mouth is missing or the eyes cannot close.
---

# Animals: One Body, Fur, Eyes, a Mouth

What makes a soft animal look alive: one body from which everything grows, the coat, the ears, the eyes, the mouth. From three furred animals (45 cm to 1.2 m) that were sent back twice: first because they had no mouth, then because the coat was smooth and the ears looked stuck on. **Do all of this in the first round.**

Sculpting in general is in `marmor-organic`, bones and weights in its section 7, walking and breathing in `marmor-animation`.

**Work in this order**

1. **Two sheets:** the whole body from four sides, and the head large: eyes, how the ear is attached, nose, open mouth with teeth, horns. No head sheet? Ask for one. The body sheet never shows enough.
2. **Size of the real animal,** written down. The boot or person on a generated sheet is often wrong: an antelope came out 39 cm high at the back, a real one has 90.
3. **The whole animal as one distance field** (`sdf_union` with a `blend`): body, neck, legs, muzzle, and everything that grows out of them, from the ears to the tail and the hoofs. Then shoulder, ribs, thigh, cheekbone and brow as wide, soft swellings in the shape itself. Under fur they show less than you think, so make them clearer than looks right in plain grey.
4. **Mouth, eyelids, bones.** See below. They need loops, so they come before any hair.
5. **Coat:** combed locks, sculpted and baked. Then tufts for the outline.
6. **Test poses:** eating from the ground, one bent step, mouth open, eyes half shut and shut.
7. **Levels, colour versions, pictures.**

## Everything grows out of the body

**The first rule for animals: pull it out of the body, do not add it.** Tail, ears, fins, back plates, horns, hoofs, claws, gills, crests, humps: on a living thing none of them is an object that was attached. The body swells first, the skin tightens or folds round the place, and only then the hard or thin part comes out. A model where a cone sits on a smooth head looks like a toy, whatever its texture.

So put all of them into the **same distance field** as the body, before the sculpt, and look at the whole in plain grey: no line may show where a part begins, except where skin really ends and horn begins.

| Part | How it grows | Build it like this |
|---|---|---|
| **Tail** | The spine goes on. Thick, muscular root as wide as the hips allow, then an even taper | The last points of the body's own `sweep`, never a second tube. The root shows in the outline of the rump |
| **Antlers** (deer) | A short stump of bone under the skin of the forehead, a rough ring on top of it, then the bare bone with its branches | Swelling on the skull (`blend` about its own radius), stump, ring, then the beam with a small `blend`. Branches leave it in a soft fork |
| **Horns** (cattle, antelope, goat) | A core of bone from the skull inside a sheath of horn that grows from a ring of skin | Swelling, collar of skin or hair, horn with rings, closest together at the foot. The tip smooth and worn |
| **Hoof** | The leg widens to a soft band, and the horn grows down from under it | Band as a flat ring melted into the leg, hoof wider at the ground than at the top, cleft cut in the field, two small dew claws behind and above. Fine rings parallel to the band |
| **Claw, nail** | It comes out of a fold of skin at the last joint of the toe, which is thicker than the claw | Swell the end of the toe, push the claw out of its middle, cut a thin groove round it. Deep and narrow from the side, curved down. A nail lies flat in a bed with a wall of skin on three sides |
| **Fin** | A fleshy, muscular root, then a thin sheet over rays | Hull or flat sweep with a wide `blend` at the root (a third of the root's thickness or more), edge at least 1.5 `voxel` thick. Rays as soft ridges that fan out from the root and end in a slightly torn edge |
| **Back plates, spines, scutes** | Bone in the skin. The skin climbs up each of them like a tent | One row along the spine, each with a foot wider than its tip, `blend` a third to half of the foot. Largest over the shoulders or the middle, smaller to both ends. Tips worn, sizes uneven |
| **Armour of large plates** | Thick skin that hardened; soft skin comes out between the plates | Raise the plates from the body, rims turned in, folds between them. Plates that slide over each other are the exception below |
| **Gills** | Slits with a flap of skin in front of each, or one bony cover with a free rear edge | A raised soft lip for each slit, then the slit cut behind it, dark inside. Three to seven in a row, each a little different in length |
| **Wing, sail, web of skin** | Skin between fingers or spines, thick at the bones | Bones as ridges in the same skin, the sheet hangs in a curve between them |
| **Crest, hump, dewlap, wattle** | Fat, muscle or folds of the skin itself | Swelling in the shape, then folds with `crease` |

Two of these as recipes. First a whole animal in one skin: tail, fins, back plates, gills, horns on their stumps.

```marmor
units("cm")
def ring(r) = [(r*cos(2*pi*i/16), r*sin(2*pi*i/16)) for i in range(16)]
def plate(y, z, h) = convex_hull([(-0.5,y-0.9,z-1), (0.5,y-0.9,z-1), (-0.5,y+1.1,z-1), (0.5,y+1.1,z-1), (-0.12,y+0.9,z+h), (0.12,y+0.9,z+h), (0,y+1.5,z+0.8*h)])
def slit(s, k, out) = tube([(s*out*2.5, -7.3+1.5*k, 1.9), (s*out*3.15, -7+1.5*k, 0.5), (s*out*2.6, -7.2+1.5*k, -1.3)], r=[0.2,0.3,0.2], cap="round")
def fin(s) = convex_hull([(s*2,-2.4,-0.8), (s*2,0.8,-0.9), (s*2,-2.2,-1.4), (s*2,0.7,-1.4), (s*6.6,1.4,-2.1), (s*6.2,2.7,-2.2), (s*6.6,1.5,-2.8), (s*6.2,2.7,-2.8)])
_body = sdf(sweep(ring(1), [(0,-13,-0.4), (0,-11,-0.1), (0,-8,0), (0,-3,0.2), (0,3,0), (0,8,-0.4), (0,13,-0.6), (0,18,0.2), (0,22,1.8)], r=[0.9,2,3,3.5,3.1,2.1,1.3,0.7,0.25]))
_grown = _body | sdf_union(fin(1), blend=1.2) | sdf_union(fin(-1), blend=1.2)
  | sdf_union(plate(-4,3.6,1.6), blend=0.7) | sdf_union(plate(-1,3.6,2.1), blend=0.7) | sdf_union(plate(2,3.2,1.9), blend=0.7) | sdf_union(plate(5,2.6,1.4), blend=0.6) | sdf_union(plate(7.8,2,1), blend=0.5)
  | sdf_union(sphere(0.95, at=(1.3,-9.6,2)), blend=0.8) | sdf_union(sphere(0.95, at=(-1.3,-9.6,2)), blend=0.8)
  | sdf_union(sweep(ring(1), [(1.3,-9.6,2), (1.8,-9,3.6), (2.6,-7.8,5), (2.9,-6.3,5.8)], r=[0.62,0.52,0.36,0.1]), blend=0.12) | sdf_union(sweep(ring(1), [(-1.3,-9.6,2), (-1.8,-9,3.6), (-2.6,-7.8,5), (-2.9,-6.3,5.8)], r=[0.62,0.52,0.36,0.1]), blend=0.12)
_gills = _grown | sdf_union(slit(1,0.4,0.9), blend=0.5) | sdf_union(slit(1,1.4,0.95), blend=0.5) | sdf_union(slit(1,2.4,1), blend=0.5) | sdf_union(slit(-1,0.4,0.9), blend=0.5) | sdf_union(slit(-1,1.4,0.95), blend=0.5) | sdf_union(slit(-1,2.4,1), blend=0.5)
  | sdf_cut(slit(1,0,1), blend=0.15) | sdf_cut(slit(1,1,1.05), blend=0.15) | sdf_cut(slit(1,2,1.1), blend=0.15) | sdf_cut(slit(-1,0,1), blend=0.15) | sdf_cut(slit(-1,1,1.05), blend=0.15) | sdf_cut(slit(-1,2,1.1), blend=0.15)
animal = _gills | to_mesh(voxel=0.22, threshold=0) | smooth_verts(0.4, 2) | smooth()
  | mat("hide", color="#6E7F86", roughness=0.6)
  | paint("#C9C0A8", roughness=0.4, faces="z>3.7 and y<-5.5")
```

- **The swelling is the trick,** not the horn: a ball half sunk into the head with a large `blend`, and the horn from its middle with a small one.
- **A slit cut parallel to the skin becomes a tunnel** where the body gets thicker: the middle of the cutter lay below the surface, and the report said `g=2`. Move each cutter outwards with the body, and read `g=`: a closed animal has 0.

The foot of a deer: soft band, two toes, dew claws.

```marmor
units("cm")
def ring(r) = [(r*cos(2*pi*i/16), r*sin(2*pi*i/16)) for i in range(16)]
def toe(s) = convex_hull([(s*0.25,-3.9,0), (s*1.5,-3.3,0), (s*2.3,-1,0), (s*2,1.7,0), (s*0.25,1.9,0), (s*0.4,-1.6,3), (s*1.4,-1.3,3), (s*1.7,0.3,3), (s*1.4,1.7,2.5), (s*0.4,1.8,2.5)])
_leg = sdf(sweep(ring(1), [(0,1.6,16), (0,1.4,11), (0,1.5,7.6), (0,0.7,5), (0,0.2,2.6)], r=[1.5,1.25,1.75,1.45,1.6]))
  | sdf_union(toe(1), blend=0.35) | sdf_union(toe(-1), blend=0.35)
  | sdf_union(torus(1.62, 0.32) | scale(1.05, 1, 1) | rot(-14, 0, 0) | move(0, 0.2, 3.1), blend=0.45)
  | sdf_union(sphere(1) | scale(0.5, 0.5, 0.9) | move(0.9, 3, 6.4), blend=0.5) | sdf_union(sphere(1) | scale(0.5, 0.5, 0.9) | move(-0.9, 3, 6.4), blend=0.5)
  | sdf_cut(convex_hull([(-0.22,-5,-1), (0.22,-5,-1), (-0.22,3,-1), (0.22,3,-1), (0,-5,3.4), (0,-0.6,3.4), (0,3,1.6)]), blend=0.12) | sdf_cut(box(12, 12, 2, at=(0, 0, -1)))
foot = _leg | to_mesh(voxel=0.17, threshold=0) | smooth_verts(0.4, 2) | smooth() | mat("hide", color="#A9835A", roughness=0.85)
  | paint("#2E2620", roughness=0.45, faces="z<2.7") | paint("#54412F", roughness=0.7, stroke=[(-1.7,-1.4,2.9), (0,-1.9,3), (1.7,-1.4,2.9)], radius=0.5, falloff=1)
```

**Then sculpt the transition,** not only the part: skin folds round the foot of a horn (`crease`), tendons that run into the hoof (`draw`), small wrinkles where a plate comes out, hair that lies over the edge. The border of the colour is uneven and soft on skin, sharp only where horn begins. In the recipes it is a plain `faces=` limit to keep them short; on the finished animal use strokes.

**What may be a part of its own**

- Eyeballs, teeth and tongue, because they really are separate and must move.
- Shells that slide over each other (beetle, crab, armadillo). Their rims turn in and vanish under the next one (`marmor-organic`, section 7).
- A horn, claw or hoof that needs its own material, breaks off or stays stiff: still **model it in the field with the body,** then give its faces their own paint and the weight 1 on one bone. Split it off only for a game that lets it come off, and then leave the stump.
- Whiskers, lashes and long single hairs.

## Ears

Ears and coat, small and complete:

```marmor
units("cm")
def ear(r, s, y) = sphere(1) | scale(r, 0.7*r, 2.3*r) | rot(-14, 20*s, 0) | move(2.7*s, y, 5.4)
_raw = sdf(sphere(1) | scale(3.6, 4.6, 3.6)) | sdf_union(sphere(1) | scale(1.9, 2.6, 1.7) | move(0, -4.6, -0.9), blend=1.6)
  | sdf_union(ear(1.5, 1, 2.2), blend=1.1) | sdf_union(ear(1.5, -1, 2.2), blend=1.1)
  | sdf_cut(ear(1.12, 1, 1.45), blend=0.3) | sdf_cut(ear(1.12, -1, 1.45), blend=0.3) | to_mesh(voxel=0.23, threshold=0)
def lock(i, y, d) = [(3.6*sqrt(max(0.15, 1 - (y + d*k)*(y + d*k)/26))*cos(2.4*i + 0.02*k*sin(3*i)), y + d*k,
  3.6*sqrt(max(0.15, 1 - (y + d*k)*(y + d*k)/26))*sin(2.4*i + 0.02*k*sin(3*i)) - 0.9*clamp(-0.4*y - 0.5, 0, 1), 0.4 + 0.15*k) for k in range(5)]
_high = _raw | smooth_verts(0.5, 2) | subsurf(2)
  | sculpt([lock(i, 3.4 - 10.2*i/340, 0.25 - 0.12*i/340) for i in range(340)], brush="draw", symmetry="x", radius=0.32, strength=0.5)
  | sculpt([lock(i + 0.5, 3.4 - 10.2*i/340, 0.25 - 0.12*i/340) for i in range(340)], brush="draw_sharp", symmetry="x", direction="subtract", radius=0.16, strength=0.6)
  | smooth_verts(0.3, 1) | mat("fur", color="#B98A55", roughness=0.85)
  | paint("#D9B98A", mask="noise", scale=3, softness=0.5, opacity=0.6)
  | paint("#4E3420", mask="crevices", width=0.12, opacity=0.8) | paint("#EBD0A4", mask="ridges", width=0.12, opacity=0.6)
head = _raw | smooth_verts(0.5, 4) | remesh(mode="quad", faces=2800, preserve_sharp=120) | smooth() | bake(from=_high, resolution=1024)
```

- **An ear that is only pushed into the head always looks stuck on,** however good its paint. Join it in the field, `blend` about half of its thickness, on a narrow stem that widens into a bowl.
- **The hollow runs on into the head.** Cut it with a smaller copy of the ear, moved forwards and a little down.
- Rim at least 1.5 `voxel` thick, or it comes out torn. No `shrinkwrap` for ears: the nearest surface of a thin sheet is often its other side.
- Give each ear a bone of its own at the stem, with the weight fading out over the soft join.

## Fur is locks, not noise

Noise gives felt, long scratches give wood. A coat is thousands of single locks that overlap like tiles.

- **Comb it with a table first:** 20 to 40 places on the body, each with direction, length and width of the hair; blend between them. From the nose backwards, down the neck and legs, whorls where the drawing has them.
- **A lock is 5 to 8 times as long as wide:** 5 on the face, 6 on the body, 7 or more on breast and nape. Clearly wider looks like straw or scales. Used on an antelope 0.9 m high at the back: face 4.5 x 0.9 mm, body 15 x 2.5, breast 25 x 3.4.
- **Shape of one lock:** round across, rising slowly from the root, highest near the tip, then a quick end that lies over the next lock. Hence the pressure in the recipe, which grows along the stroke.
- **Vary each one:** length and width by 20 %, direction by about 10 degrees, a slight bend. Equal locks look like scales.
- **Very short round the eyes, lips and nostrils.** Long hair there bunches up when the lid closes.
- **No dark holes between the locks.** Cover every place about six times, and do not let the grooves reach the bottom.
- **Colour belongs to the lock, not to the place:** take the colour at its root for its whole length. The border of every marking is then torn by itself, as on a real animal.
- **What the recipe can carry:** `sculpt` moves points, so one part of 200,000 faces holds about a thousand clear locks: a head, or a small or distant animal. One list takes 512 strokes; use several calls and `symmetry="x"`.
- **For an animal seen up close, compute the coat per pixel of the texture** in a script of your own (Python with numpy) and hand Marmor or the engine finished pictures. For every pixel take its place on the skin; look up the locks near it in a grid; with `t` = way along the lock (0 to 1) and `v` = way across (-1 to 1) the height is about `(0.2 + 0.5*t) * (0.45 + 0.55*sqrt(1 - v*v)) * min(1, (1 - t)/0.1 + 0.25)`, plus two fine cosine strands over `v`. **The highest lock wins.** The slope of the height gives the normal map, the height itself the occlusion. A whole antelope at 2048 px takes minutes, not hours.
- Look first whether the project already has such a script.

**Tufts break the outline.** A baked coat is still smooth against the sky. Some hundred small solid locks (7 points, 6 triangles) on breast, nape, tail, cheeks, elbows and belly:

- They take **the UV and the normal of the skin under them,** so they need no picture, no alpha, and fit every colour version by themselves.
- Flat on the back (lifted by an eighth of their length), standing off on breast, nape and tail (a quarter).
- Hair cards (`marmor-hair`) are for manes and long hair, not for a short coat.

**A small loose hide or pelt** (an item of 40 cm) is the other way round: sculpted locks break into thousands of UV islands that do not fit the small textures of the far levels. Bake a smooth skin with the fur painted on it, and lay rows of cut-out cards over it (`trim_sheet(..., cutout=true)` and `feather_row`), most of them along the border. Put the skin in `ao_alone`, or it bakes black under the cards.

## Eyes

- **Large and dark looks alive; a bright, thin iris with a small pupil looks frightened.** Pupil about half of the visible eye, a narrow dark brown ring, one small light dot, hardly any white.
- A real eye has a **pointed inner corner** with a dark tear line and a thick dark rim of the lid.
- Short lashes on the upper lid of the main eye only. Long ones make a cartoon.
- **Two bones for each eye,** upper and lower lid, both with their axis through the two corners. Recipe with weights: `marmor-characters`, section 8. The corners weigh 0 and the edges as much as they need to meet: solve that per point, a plain ramp leaves a slit.
- The line where the lids meet lies about a third of the way up from the lower lid. The upper lid does most of the way: 53 and 31 degrees on the antelope.
- Lift the lid until it clears the eyeball open, half shut **and** shut. The outer edge of the lid lies just under the skin of the head, or a ring shows round the eye.
- Several pairs of eyes: every eye gets its bones, not only the first pair.
- Write the angles for "shut" into the `RIG.md`.

## Mouth, nose

- **Every animal that eats needs one that opens,** also when nobody asks for it: lips, a dark hollow, gums, single teeth, a tongue, a `jaw` bone.
- **Model it open and turn the jaw shut** for the rest pose. Both lips then meet exactly, and the inside has skin.
- Round the corner of the mouth. A sharp slot tears when it opens.
- The dark line of the lips begins a little in front of the corner, or a dark patch shows there when the mouth opens. Hair at the corner: compute it in the open form, the closed one smears.
- Teeth start on the gum itself. Grazers have front teeth below and a hard pad above; rodents have long front teeth in both jaws. Look it up for the animal you make.

**Nose:** leather, small cells with grooves (a `voronoi` pattern), darker and smoother than the coat, with real hollows as nostrils.

**Weights:** compare real distances to the bones, not distances divided by the size of the bone. Otherwise the outer toes hang on the wrong leg, and nobody sees it in the standing pose. **Let the head bone reach to the tip of the beak or snout.** If it ends between the eyes, the neck bones are nearer to the tip than the head bone, and a beak that is modelled straight bends as soon as the neck turns. Check it in the exported file: no point of the snout may carry weight of a neck bone.

## The functions made for animals

Each step above has a function. Points can be read from the reference sheet in pixels; scale the finished parts at the end. Reference: `marmor spec --topic procedural`.

| Step | Function |
|---|---|
| Trunk, neck, legs, toes, tail in one skin | `sdf_cones(ROWS, mirror="x")`, a row is `(x0,y0,z0,r0, x1,y1,z1,r1, blend, squash, 1 or -1 to cut)`. Write the left half only |
| Fins, webs, back plates | `sdf_plates([outlines], t, taper=)`, melted in with `sdf_union(blend=)` |
| Muscles, brow, folds, gills, overlapping plates | `sdf_displace(expr=, bound=)` with `strokes(LIST)`, `bump()`, `table()`, `sum(... for ... in LIST)` |
| A mouth that opens | `sdf_mouth(hinge=, front=, open=, corner=, upper=, lower=)`, last step before `to_mesh`. It is handed over shut, with the weights of the bone `jaw`. **`neck=(depth of the jaw, end)` whenever neck, chest or legs hang below the head**, or they turn with the jaw and come out in slices |
| Thin walls, edges, holes and small parts on a large body | `to_mesh(voxel=0.05, detail=0.01)`: the mesh adapts by itself, large faces on calm skin and small ones where the shape bends. Take the voxel for the calm skin and a detail of about half the thinnest wall. First choice; `fine=` is for a place that must be fine although it is calm |
| A fine face on a wide body | `to_mesh(voxel=2.5, fine=(x0,y0,z0, x1,y1,z1, 0.9))`: a box with small steps, one closed mesh. A box far outside in two axes makes only a slab fine: good for flat wings. **The lower jaw is meshed open:** the box must also reach down to where it stands at `open=` degrees, or its edge comes out like a saw |
| Eyelids | `eyelids(head, at=, r=, look=, corner=)` and `eyelid_bones(...)` with the same eye. The log names the angle that shuts each. Take `look` from the normal of the skin at that place and set the ball about 0.3 r under it. If a lid only shuts with angles far from the log, something is wrong with the bones or the eye sits too deep: do not tune the angle |
| Weights | `armature(weights="capsules", radii=[...], keep="jaw")`. Radius 0 for the eyelid bones, or a shut eye pulls the head along |
| Scales, stripes, spots, gums, wet skin | `paint(expr=)` with a colour, `roughness=` or `height=` |

- **Paint the lids with the same formulas as the head** (one `def` for both). In a colour of their own they look like rings.
- Name what many layers ask for, `RAISED = "at(flesh)"`: it is worked out once per point. The depth under the plain head finds gums and throat, the height over the plain flesh finds plates, fins and gills.
- `voxel` at most the radius of the thinnest tip, or claws break into crumbs. Try shapes at one and a half times the final voxel and small textures; the paint of 40 layers is most of the time.
- Teeth: short `tube`s with their root in the gum, tongue: `sdf_cones` in a stretched space, then `scale` it flat. Each gets `vgroup("jaw")` or `vgroup("head")` and the same bones with `weights="none"`; `game_ready` joins all to one skin.
- **Teeth of a wild animal are never clean.** Store the way from root to tip once, `WAY = "x = abs(x); along(ROOTS)"` with one row `(root, tip)` a tooth, and disturb it with noise before each step: ivory, then yellow over the lower half, brown over the lower third, nearly black tartar right at the gum, a few spots, fine streaks lengthwise, a paler worn tip. Rough at the root, glossy at the tip. Look at the line where the tooth leaves the gum, not at the whole tooth: the root is hidden, so stains painted too low are never seen. The same for claws and hooves, with dirt instead of tartar.
- **Seams of teeth, claws and horns face inwards:** `hide_seams(toward=middle of the mouth)`, or stripes show on the front of the fangs. Neighbours need a gap between their roots. See the UV skill, section 3.
- `smooth()` on teeth and claws, or the bake shows their flat sides.
- **Colour versions:** bake them all again together after any change of shape or weights. The layout of the texture changes with them, and an old colour picture no longer fits.

```marmor
BODY = [(0,0,0,1.1, 0,-2.6,0.1,0.85), (0,-2.6,0.1,0.85, 0,-4.4,-0.1,0.55), (0,0,0,1.1, 0,3,-0.2,0.35)]
BROW = [(0.5,-3.2,0.8, 0.75,-2.4,0.85, 0.25, 0.12), (-0.5,-3.2,0.8, -0.75,-2.4,0.85, 0.25, 0.12)]
STRIPES = [(-0.6, 0.12), (0.1, 0.18), (0.9, 0.2), (1.7, 0.14), (2.4, 0.1)]
SCALES = "smoothstep(0, 0.35, cells(x*7, y*5, z*7))"
INSIDE = "smoothstep(0.05, 0.09, -at(head))*(y < -2.2)"   # how deep under the skin of the shut head: the mouth
def hide(part) = part | mat("skin", "#5C7F78", 0, 0.45) | paint("#B9B48F", expr="smoothstep(0.1, -0.6, nz)") | paint("#24393B", expr="0.8*max(bump(y - at_, w) for at_, w in STRIPES)*(nz > -0.2)")
  | paint("#B8707A", expr="INSIDE") | paint(roughness=0.2, expr="INSIDE") | paint(height=0.02, expr="SCALES*(1 - INSIDE)")
head = sdf_cones(BODY, blend=0.6) | sdf_displace(expr="strokes(BROW)", bound=0.15)
skin = head | sdf_mouth(hinge=(0,-2.1,-0.1), front=(0,-5,-0.35), open=28, corner=0.6, wall=0.14, roof=0.2, floor=0.2, lip=0.05) | to_mesh(voxel=0.05, threshold=0)
  | hide()
def lid(s) = eyelids(head, at=(s*0.66,-2.85,0.5), r=0.24, look=(s*0.9,-0.35,0.25), corner=(0,-1,-0.3), names=("lid_up"+side(s), "lid_low"+side(s))) | hide()
def side(s) = "_L" if s > 0 else "_R"
def lid_bones(s) = eyelid_bones(at=(s*0.66,-2.85,0.5), r=0.24, look=(s*0.9,-0.35,0.25), corner=(0,-1,-0.3), names=("lid_up"+side(s), "lid_low"+side(s)))
BONES = [("body",(0,2,0),(0,-1,0)), ("head",(0,-1.6,0),(0,-4.5,0.1),"body"), ("jaw",(0,-2.1,-0.1),(0,-4.6,-0.4),"head")] + lid_bones(1) + lid_bones(-1)
skin = skin | armature(bones=BONES, weights="capsules", radii=[1.1, 0.8, 0.5, 0, 0, 0, 0], keep="jaw")
lids = [lid(1), lid(-1)] | armature(bones=BONES, weights="none")
eyes = [sphere(0.24) | move(s*0.66,-2.85,0.5) | mat("eye", "#1A1210", 0, 0.05) for s in (1,-1)] | vgroup("head") | armature(bones=BONES, weights="none")
skin = skin | pose("jaw", (24,0,0), contact=true)
```

## Beaks, horn, claws: hard parts are straight

A first beak came back as "wobbly": its axis had four measured points and its tips were soft little fingers.

- **Lay a ruler on the reference image.** Upper edge and lip line of a beak are straight, or one single bow. Take the axis and the radius from these two lines: one cone, two at most. Many measured points make waves.
- **It grows out of the head** (same field, wide `blend` at the root only), but blends of 1 to 3 along the horn itself keep its edges crisp.
- **Blades and tips:** a chain of cones along a smooth curve (Catmull-Rom, 4 to 5 steps a point), the radius swelling once and then running to a point. `squash` 2 to 2.5 makes a broad flat blade. Thin flat plates look like cardboard here.
- **A keel** along the ridge (`smoothstep(3.6, 0.3, x)`) and one groove from the nostril to the tip say "horn".
- **Paint:** no scales, no wrinkles, no freckles. Fine lines lengthwise, a paler ridge, darker tips, roughness 0.25 to 0.3.
- **Enough triangles:** `attr("detail", expr="2.3 if y < BEAK else 1")` before `game_ready`, or the simplified outline wobbles again. Test the hard part alone, without wings and legs: seconds instead of minutes.

**Bones too:** the shaft of a long bone is stiff and straight. Only the joints at both ends swell and carry relief. Build the shaft from short cones on one line with `blend=0`: many overlapping melted cones on one line make lumps.

## Wings of skin, webs, sails

Bats, flying reptiles, gliders, webbed feet. For feathers read `marmor-feathers`.

- **Bones first:** upper arm, forearm, a short thumb with a claw at the wrist, then 3 or 4 long fingers that fan out from the wrist. The fingers are thin cones of the body, the skin lies between them and stands out a little less than they do.
- **Skin:** `sdf_plates` between two neighbouring fingers, with a free edge that is hollowed by 5 % towards the wrist. One more piece runs from the last finger over the elbow to the flank, one in front from the shoulder to the wrist. Plates must be flat: cut each outline into triangles from the wrist. Thickness at least 1.3 voxels, melted in with a small `blend`.
- **Weights:** `armature(weights="capsules", web=)` with `web` a little larger than the thickest finger. Without it each bit of skin sticks to the nearest finger, tears into steps and does not pleat.
- **Folding:** the upper arm back along the body, the forearm forward again, the fingers back in a narrow fan (each about 10 degrees apart), then the whole wing tilted down against the flank. The skin then lies in pleats between the fingers. Test spread, half and folded: only the half pose shows a finger that turns the wrong way.
- **The folded wing is a shell of its own.** Turning bones never folds a wide skin into the smooth wing of a resting animal: it crumples into shards. Sculpt the resting wing as its own part and let the two swap:
  - Shape: the body cones made about 8 % thicker, minus the same body made smaller (`sdf_cut` with `sdf_offset`), cut with `sdf_intersect` to the outline of the wing seen from the side (`sdf_plates`, thick). It then hugs back and flank. Add thin cones for the finger tips that stick out behind and a thicker roll where the arm lies folded.
  - Pleats: the angle around the wrist, `s = atan2(...)/6; s - floor(s)`, as height: a fan in which each fold lies over the next one. Let it fade towards the middle of the back.
  - Bones: `fold_L` and `fold_R` under the chest. At rest the shell has scale 1 and the upper arms of the open wing have scale 0.03 **and are moved into the body** by about half its width: skin that belongs half to the body and half to the arm would otherwise stand out through the shell. In the air the shell has scale 0.01. Swap while the wing is half folded and moving fast.
  - Bake: `ao_alone=["folds*"]`. In the rest pose the open arm goes through the shell, and without this both get black stains. Look at the shell from above and close: scraps of the open wing show there first.
- **An animal that walks on its wing hands** (flying reptiles, bats on the ground) gets a walking leg as its own shell instead of a resting wing: upper arm, forearm, hand with claws, and behind it the narrow fan of folded skin. Give it bones of its own (`walk_arm`, `walk_fore`, `walk_hand`, `walk_fan`) so it can really step, radius 0 for them on the body and radius 0 for all others on the shell. It swaps with the open wing in the same way.
- **When a wing shrinks into the body,** weigh the skin near it by its distance from the body: `vgroup("wing", expr="smoothstep(0.4, 2.6, at(flesh))")`. What lies on the body stays, what stands out goes. Put a plain flank (the trunk alone, 1.5 mm smaller, painted like the skin, weights of the trunk only) under it, so that no hole shows; add it to `ao_alone`, or it bakes black.
- **Two wings on one side** (front and hind pair): each wing listens only to its own bones. Make one vertex group per wing, split along the line between them, and let `armature` use only that group for its bones. Otherwise the hind wing pulls at the skin behind the front elbow and it crumples on every beat. Split upper arm and forearm along one line through the elbow in the same way.
- **Skin inside the shoulder joint rises on the down beat** and stands above the back as scraps. Let the skin meet the flank lower than the joint, and look at the lowest point of the beat from behind.
- **The skin of the first finger:** the leading finger is bent, so the outline of the first plate must run along its joints, not straight from wrist to tip, or a slit stays open.
- **Thin plates have ragged edges** at the usual voxel. Make them thinner and round them: `sdf_plates(..., 1.8) | sdf_offset(0.8)`.
- **Paint:** darker or warmer towards the tip, thin branching veins from the fingers, paler between body and elbow, the pattern of the tip measured as a share of the wing's length, so that front and hind wings match. The underside warmer than the top.

## Levels, colours, pictures

| | Close | Middle | Far |
|---|---|---|---|
| Antelope 0.9 m at the back, 40 bones | 28,800 triangles, 2048 px | 8,100, 1024 px | 1,700, 512 px |
| Small animal 45 cm, 34 to 40 bones | 18,000, 2048 px | 5,200, 1024 px | 1,000, 512 px |

- Far level: no lids, lashes, teeth or tufts. Paint the eye on, or keep the ball.
- **Black patches in the far level** are thin parts (ears, tail) that took their shading from the other side. Throw away every sample whose normal looks away from the face it is baked onto. Paint only that level again.

**Colour versions** change the colour picture alone. Shape, normals and roughness stay. Not every creature of one planet is red with white armour: ask which place it lives in and let the colours hide it there.

**Pictures to look at before you show it:** side, front, back, round the whole animal; the head large with the mouth shut and open; every eye open, half shut and shut; the eating pose; all levels side by side; all colours.

| Looks wrong | Cause | Do |
|---|---|---|
| Thin stripes on teeth or horns | Seams of the texture on the visible side | `hide_seams(toward=)` |
| Teeth too clean, like a toy | One colour | Stains by the way from root to tip, darkest at the gum |
| Horn, fin, tail or claw looks glued on | Added as an object on smooth skin | Same field: swelling first, then the part, then folds round its foot |
| Ears stuck on | Separate parts pushed in | Same field, wide `blend`, hollow into the head |
| Coat like straw | Locks too thick and stiff, all in one direction | A third narrower, bend and vary them, finest on the face |
| Coat like scales or feathers | Locks too wide, all equal | Narrower, 20 % variation, more overlap |
| Shaggy, dirty | Locks lifted too high, grooves too dark | Half the height, a floor under the grooves |
| Smooth against the sky | No tufts | Some hundred solid ones, most on breast, nape, tail |
| Frightened stare | Light iris, small pupil | Dark, pupil half of the visible eye |
| Eyeball comes through the lid | Lid on the smooth radius | Lift it, test it half shut |
| Several small eyes side by side leave gaps when shut | `look` guessed, not measured; ball too deep in the head | Mesh the head, read the normal at each eye, use it as `look` |
| Hair bunches on the shut lid | Long hair near the eye | The shortest hair of the body there |
| Nicks like saw teeth along the lower lip or beak | The `fine=` box ends at the shut mouth; the jaw is meshed `open=` degrees lower | Turn the tip of the jaw about the hinge and stretch the box to it |
| Wobbly beak or horn | Axis with many measured points, too few triangles | One straight cone, `attr("detail")` |
| Shut lids are ragged and leave gaps | Too few triangles left on them | `attr("detail", expr="4")` on the lids before `game_ready` |
| Legs or neck in slices, wavy throat | They turn with the opening jaw | `sdf_mouth(neck=)` |
| The front edge of a wing moves with the mouth, or spikes stay when the wing is shrunk | The jaw holds part of what stands beside the head | `sdf_mouth(side=(half width of the head, end))` |
| Wing skin in steps when folded | Each point on one finger | `armature(web=)` |
| Smeared corner of the mouth | Coat computed on the closed mouth | Compute it on the open form |
