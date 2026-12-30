---
name: marmor-organic
description: The step-by-step workflow for organic objects in Marmor - trees, trunks, bark, roots, leaves, fruit, plants, creatures, bones, horns, rocks, ore, soil - anything that grew or eroded instead of being machined. Block out, sculpt a dense mesh with brush strokes, rebuild clean quads, bake the sculpt onto them, with a check after every step and a table that adapts the steps to the object. Also animals and creatures that get rigged: hand-laid cage, weights, one skeleton, and for soft animals fur, ears, tail, horns, hoofs, claws, fins, gills and back plates that grow out of the body instead of being added, eyelids that close, a mouth that opens. Use when the object is organic or natural, when a model looks too smooth, too regular or like plastic, or when the user asks for an animal, for fur, or to sculpt or rig a creature.
---

# Organic Models: Block Out, Sculpt, Quads, Bake

Machined shapes come from cuts and bevels. Grown and eroded shapes need a different order of work: get the big form right, brush the surface on a dense mesh, rebuild clean quads, then bake the brushwork onto them. **Follow these steps for every organic object**, and adapt them with the table below. Option lists: `marmor spec --topic procedural` (distance fields), `--topic sculpt`, `--topic remesh`, `--topic painting`.

## 1. The Workflow

| Step | Do | Go on only when |
|---|---|---|
| 1. Read the reference | Split the object: what grew or eroded (this skill), what was built (`marmor-modeling`). Note which way bark, cracks and fibres run, and where the swellings, forks and scars are | You can say in one sentence what makes the surface look alive |
| 2. Block out | The big form only, as a distance field or a few solids. No detail | The outline matches the reference from two sides, seen in plain grey |
| 3. Sculpt the high mesh | Large swellings, deep cracks, fine cracks, knots or chips, in that order (section 3) | A plain grey close-up already shows which material it is, without colour |
| 4. Paint the high mesh | Three to five soft layers that follow the relief: grooves dark, ridges light, grain along the limb (section 5) | No stripes, no camouflage spots |
| 5. Build the low mesh | Quads from the smooth block-out, pulled onto the big swellings (section 4) | All quads, poles under about 5 %, no sliver, the outline still right |
| 6. Bake high to low | `bake(from=_high)`: colour, normals, roughness, occlusion | 0 % of the texels without a source; a close-up looks like the high mesh |
| 7. Add the thin parts | Plants: leaves, twigs, stalks, rootlets as separate light parts. Animals: only eyes, teeth, tongue; everything else is already in the block-out (section 8) | Their feet disappear in the bigger limb |
| 8. Export and show | `game_ready(...)` for a game asset | You have looked at the model, a close-up, and the close-up again with `+wire` |

Steps 2 and 3 decide the result. If the grey close-up looks like a smooth pipe or a melted candle, no texture will save it: go back. Keep the picture of every step, so the user can see how it got there and choose an earlier one.

**Adapt it to the object:**

| Object | Block out | Sculpt | Paint |
|---|---|---|---|
| Tree, trunk, root, horn | Lobed, twisted sweeps melted together | Long cracks along the limb, plates between them, ringed knots | Grain along each limb, dark crevices |
| Rock, ore, cliff | Hulls with flat faces, the gaps closed in the field (section 6) | Corners broken off along planes, a few cracks, fine noise. Ore goes inside the cracks | Light tops and edges, dark sides, dirt from below |
| Creature, hand, bone that stands still | Limbs and joints as sweeps and balls, a larger `blend` | Muscles with `clay_strips`, folds with `crease`, soft `smooth` passes | Large soft patches (`softness=0.5`), darker folds, no grain |
| Creature or character that gets animated | A cage laid by hand, with loops at the joints (section 7) | On the same cage, subdivided further | The same |
| Animal with fur | Body, muzzle and ears in one field (section 8) | Combed locks, no noise | Colour lock by lock, dark leather nose |
| Leaf, petal, fruit, mushroom | `sheet`, `convex_hull`, `revolve` | Usually none | Pictures or patterns on the part's own UVs |
| Robot, armour, space suit | Hard plates from sections and hulls with bevels (`marmor-modeling`); only the soft suit under them as a field | Folds that run from joint to joint on the suit | Suit: weave and dust. Plates: `marmor-texturing`. Joints: `marmor-game-assets`, section 5 |
| Stylised, a few hundred triangles | A cage and `subsurf`: `marmor-topology` skill | None | Flat colours |

**Sculpt only what the reference shows.** A stylised picture with painted lines often needs strokes of paint, not brushwork.

**What a real one took:** a tree 40 cm high, 21 limbs and scars in one field at `voxel=0.15` cm, 190,000 quads after `subsurf(1)`, 441 brush strokes in five calls (5 seconds), a cage of 5,778 quads, a 4096 px bake. The whole planter came to 37,886 triangles in 66 seconds.

## 2. Block Out: Melt the Limbs

```marmor
def lobed(n, a) = [((1 + a*cos(2*pi*i/4))*cos(2*pi*i/(4*n)), (1 + a*cos(2*pi*i/4))*sin(2*pi*i/(4*n))) for i in range(4*n)]
trunk = sdf(sweep(lobed(6, 0.1), [(0,0,-0.1), (0.04,0.02,0.35), (-0.05,0,0.8), (0.03,0.03,1.3), (0.12,0,1.75)], r=[0.3,0.2,0.17,0.13,0.07], twist=55))
  | sdf_union(sweep(lobed(5, 0.1), [(-0.03,0,0.75), (-0.3,0.05,1.05), (-0.5,0.02,1.2), (-0.8,0.08,1.5)], r=[0.12,0.1,0.085,0.05], twist=60), blend=0.09)
  | sdf_union(sweep(lobed(4, 0.12), [(0,0,0.4), (0.2,-0.05,0.13), (0.42,-0.16,0.03), (0.72,-0.2,-0.06)], r=[0.12,0.12,0.08,0.05], twist=35), blend=0.1)
  | sdf_union(sweep(lobed(4, 0.12), [(0,0,0.4), (-0.18,-0.12,0.14), (-0.34,-0.3,0.04), (-0.5,-0.56,-0.06)], r=[0.12,0.12,0.08,0.05], twist=-35), blend=0.1)
  | sdf_union(sweep(lobed(4, 0.12), [(0,0,0.4), (-0.03,0.2,0.13), (0.06,0.42,0.03), (0.02,0.7,-0.06)], r=[0.12,0.12,0.08,0.05], twist=35), blend=0.1)
  | sdf_union(icosphere(0.12, subdivs=2, at=(0.1,-0.08,0.62)), blend=0.07)
  | to_mesh(voxel=0.035, threshold=0)
```

What makes it look grown:

- **No straight tapers.** Give every limb four to seven points and move each a little sideways and every radius up or down by about 10 %.
- **A lobed profile with `twist`** instead of a circle: the muscles of the trunk run round it.
- **`blend` about half the radius of the thinner limb.** Less leaves a crease, more swallows the limb.
- **Start a branch inside the trunk**, not on its surface, and let roots end below the soil.
- **Old scars:** a ball half sunk into the limb, with a small blend.
- `threshold=0` keeps the size; the default grows the shape. `voxel` about a quarter of the thinnest radius. A warning about coarse voxels is fine for a first look.

A chain of `add(b, blend=)` or a `skin()` over a skeleton does the same for two limbs, but both fail where three limbs meet close together. The field never does.

## 3. Sculpt: the Order Matters

1. `smooth_verts(0.5, 2)` takes the steps of the voxels away.
2. `subsurf(1)` or `(2)`: **the brush radius must be at least three edge lengths**, or the strokes tear into saw teeth.
3. A **weak** `displace` with noise, for unevenness. After the cracks it is refused, because the walls of a crack pass through each other.
4. Broad swellings first (`draw`), then deep cracks, then fine ones (`draw_sharp`, `direction="subtract"`), then knots.
5. `smooth_verts(0.35, 1)` takes the sharpness of the tool away.

- **One call per brush**, with all its strokes in a list: `sculpt([[...], [...]], brush=...)`. 160 strokes on 190,000 faces take about 2 seconds.
- **A fourth number per point scales the pressure.** Let it rise and fall along the stroke, so cracks begin and end thin.
- **Depth is about strength² x radius.** `radius=0.05, strength=0.75` cuts 0.028 deep.
- Points need not lie exactly on the surface, they snap to it.
- **Cracks run nearly parallel to the limb**, wander a little, break off and start again. Crossing lines look like a net. Stop them where one limb enters another.
- Generate the strokes with a short script of your own (Python, JavaScript) from the same limb points: walk along the limb, put each point at an angle round it, vary the angle slowly. Fixed `seed`s keep it repeatable.
- **A knot:** a ring of `draw` strokes, a second larger ring, then one `draw` dab with `direction="subtract"` in the middle.

## 4. Clean Quads That Carry the Sculpt

```marmor
_raw = sdf(sweep([(1.1,0),(0.7,0.7),(0,1.1),(-0.7,0.7),(-1.1,0),(-0.7,-0.7),(0,-1.1),(0.7,-0.7)], [(0,0,0), (0.05,0,0.4), (-0.05,0,0.8), (0.03,0,1.2)], r=[0.26,0.2,0.18,0.15], twist=40))
  | sdf_union(icosphere(0.1, subdivs=2, at=(0.12,-0.12,0.7)), blend=0.08) | to_mesh(voxel=0.04, threshold=0)
def line(a, w) = [((0.3-0.13*k/9)*cos(a + w*sin(k*1.3+a*5)), (0.3-0.13*k/9)*sin(a + w*sin(k*1.3+a*5)), 0.12+0.98*k/9, 0.35+0.65*sin(pi*(k+0.5)/10)) for k in range(10)]
_high = _raw | smooth_verts(0.5, 2) | subsurf(2) | displace(0.012, "marmor_noise", scale=0.2, seed=3)
  | sculpt([line(2*pi*i/9 + 0.35, 0.06) for i in range(9)], brush="draw", radius=0.08, strength=0.45)
  | sculpt([line(2*pi*i/9, 0.08) for i in range(9)], brush="draw_sharp", direction="subtract", radius=0.05, strength=0.75)
  | sculpt([line(2*pi*i/14 + 0.2, 0.1) for i in range(14)], brush="draw_sharp", direction="subtract", radius=0.03, strength=0.7)
  | smooth_verts(0.35, 1)
  | mat("bark", color="#7C6454", roughness=0.9)
  | paint("#A38A77", roughness=0.9, opacity=0.45, mask="noise", amount=0.35, scale=0.02, stretch=(0, 0, 6))
  | paint("#3E2F28", roughness=0.95, opacity=0.85, mask="crevices", width=0.03)
  | paint("#B59C88", roughness=0.85, opacity=0.6, mask="ridges", width=0.03)
_cage = _raw | smooth_verts(0.5, 6) | remesh(mode="quad", faces=420, preserve_sharp=120)
_lump = _high | smooth_verts(0.5, 14)
trunk = _cage | shrinkwrap(_lump) | smooth() | bake(from=_high, resolution=1024)
features(trunk)
```

- **Remesh the smooth field, not the sculpt.** On the sculpt the quads follow every crack. `game_ready` alone also works, but leaves dense triangles without order.
- **`preserve_sharp=120`** stops the remesh from pinning loops to the last bumps of the surface.
- **Leave thin twigs and rootlets out of the field** you remesh. One thin twig makes the whole layout fall back to paired triangles (the log then says `paired`). Add them as separate `tube`s with their foot in the bark.
- **`shrinkwrap(_lump)`**, a strongly smoothed copy of the sculpt, moves the big swellings into the outline. The cracks stay in the normal map.
- **Check** `features(trunk)`: poles under about 5 %, no slivers. Then look at it with `view="iso+wire"`.
- In a game asset, bake each sculpt onto its cage like this first, then call `game_ready(...)` with a `target_tris` above the sum of the parts. Then the quads of LOD0 stay as they are.

## 5. Paint Grown Surfaces

| You want | Layer |
|---|---|
| Dark cracks, dirt in the folds | `mask="crevices", width=` the width of a crack |
| Worn or dry high lines | `mask="ridges", width=` the same |
| Fibres, bark grain | `mask="noise", scale=` thickness, `stretch=(x,y,z)` along the limb; the length of the vector is the elongation, 4 to 8 |
| Grain along limbs that point different ways | One such layer per limb, each with its own `stretch` and `faces="x>0.2 and z>0.8"` |
| Large colour changes | `mask="noise"` with a `scale` of about a limb's width, `opacity` 0.4 to 0.6 |

- `cavities` and `edges` look for hard edges. On a sculpt they give camouflage spots. Use the two masks above.
- Keep three to five layers with an `opacity` of 0.4 to 0.7 and colours close together. One strong layer looks like stripes.

**Leaves.** `sheet(..., uv=true)` gives the leaf its own UVs, from the first row to the last and from side to side. A picture of one leaf then fills it once, veins included: `paint(image="leaf.png", mapping="uv", faces="tag:front")`. Without a picture use a pattern:

```marmor
leaf = sheet([[(-0.01,0,0), (0,0,-0.004), (0.01,0,0)], [(-0.09,0.12,0.05), (0,0.13,0.03), (0.09,0.12,0.05)], [(-0.11,0.28,0.07), (0,0.29,0.04), (0.11,0.28,0.07)], [(-0.06,0.44,0.03), (0,0.45,0.01), (0.06,0.44,0.03)], [(-0.005,0.56,-0.05), (0,0.56,-0.052), (0.005,0.56,-0.05)]], t=0.006, uv=true)
  | mat("leaf", color="#5F7F55", roughness=0.6)
  | paint("#86A266", pattern="stripes", scale=0.16, width=0.25, angle=35, mapping="uv", opacity=0.6, faces="tag:front")
  | paint("#46573F", roughness=0.75, faces="tag:back")
stalk = tube([(0,0.01,0), (0,-0.08,-0.03), (0,-0.16,-0.1)], r=[0.007,0.009,0.013]) | mat("stalk", color="#6E554B", roughness=0.85)
bake(resolution=512)
```

Fold the leaf along its middle row, bend it down towards the tip, and make two or three different leaves instead of copying one twenty times.

**Reeds, grass, plumes.** A thin closed core and 3 to 4 crossed cards round it, one picture of fine hairs with alpha, cutoff 0.4. About 200 triangles a plume; further away 3, then 2 cards, the core stays.

- Bend the normals of the cards half away from the stalk and a little up, or every single card shows in the light.
- Where the picture is empty, fill its colour with the colour of the hairs, not black. A dark edge appears in the small levels of the texture otherwise.
- A card is two sheets back to back, 3 to 4 mm apart, when the engine's material does not turn the normal on back faces; one sheet is dark on one side.
- Rings on stalks, trunks and horns: uneven distances, thin, broken by noise. Even dark rings look printed.
- **Empty the alpha of the whole leaf picture first,** then draw the leaves. Otherwise thin lines show at the edges of the sheets.

**A low plant for 250 triangles:** one drawn stem on a sheet folded along its middle, a second sheet across it, because leaf pairs stand crosswise. Full from above and from the side. Last level: three standing pictures and a shallow funnel with the picture from above.

- No patch of earth at the foot: it never has the colour of the ground it stands on. Let the stems start 10 cm below the ground.
- **Overlapping petals:** put every second one 2 cm further out over its whole width, the edges too. If only its middle stands out, the edges cut through the neighbour like saw teeth.
- **A flower that opens** has an open and a closed form with the same points in the same order. Then a shape key blends them.
- **Colour versions:** change hue and brightness of the colour picture only. Model, normals and roughness stay, and one plant becomes a whole forest.

**Bone, driftwood, a tree trunk far away need no bake.** One drawn picture that repeats along the length, box mapped, and a darker strip of it for the inside of holes. A dusty foot on such a thing is the same pattern tinted with at most 35 % of the ground's colour, with a noisy border. A strip with a pattern of its own shows a line in the sun, and brown reads as a sock.

## 6. Rocks, Ore and Minerals

Rock breaks along planes, so it starts from flat faces, not from limbs. The steps are the same: blocks, sculpt, quads, bake.

```marmor
_a = convex_hull([(-0.9,-0.5,-0.1), (-0.1,-0.75,-0.1), (0,0.6,-0.1), (-0.8,0.6,-0.1), (-1,-0.1,0.45), (-0.75,-0.45,0.8), (-0.2,-0.6,0.85), (-0.05,0.3,1.05), (-0.7,0.4,0.95)], planar=true) | bevel(all, 0.02, 1, angle=28)
_b = convex_hull([(0.05,-0.8,-0.1), (0.8,-0.55,-0.1), (0.9,0.5,-0.1), (0,0.6,-0.1), (0.12,-0.62,0.6), (0.6,-0.5,0.65), (0.95,0,0.4), (0.7,0.45,0.75), (0.1,0.35,0.9)], planar=true) | bevel(all, 0.02, 1, angle=28)
_blocks = sdf(_a) | sdf_union(_b, blend=0.01)
_shut = _blocks | to_mesh(voxel=0.04, threshold=0.16)
_rock = _blocks | sdf_union(sdf(_shut) | sdf_offset(-0.2) | sdf_displace(0.03, "noise", scale=5, seed=2), blend=0.01)
def vein(d) = [(0.02,-0.72-0.05*d,0.1), (-0.02,-0.68-0.05*d,0.32), (0.03,-0.62-0.05*d,0.55), (0,-0.42,0.74+0.05*d), (0.03,-0.15,0.84+0.05*d), (0.02,0.12,0.9+0.05*d)]
def lump(r, a) = icosphere(r, subdivs=1) | scale(1, 1.5, 0.95) | displace(0.35*r, "marmor_noise", scale=0.9/r, seed=a) | rot(37*a, 61*a, 23*a)
_ore = lump(0.1, 1) | move(0.02,-0.6,0.16) | add(lump(0.11, 2), at=[(-0.02,-0.58,0.28), (0.01,-0.32,0.74)]) | add(lump(0.12, 3), at=[(0.01,-0.54,0.42), (0.03,-0.16,0.76)])
  | add(lump(0.15, 5), at=[(0.02,-0.45,0.58)]) | add(lump(0.09, 7), at=[(0.03,-0.02,0.8), (0.02,0.08,0.83)])
_open = _rock | sdf_cut(tube(vein(-0.6), r=[0.05,0.07,0.08,0.09,0.07,0.04], cap="round"), blend=0.01) | sdf_cut(tube(vein(1), r=[0.04,0.06,0.07,0.08,0.06,0.04], cap="round"), blend=0.01)
_floor = box(4, 4, 1, at=(0, 0, -0.5))
_raw = _open | sdf_cut(tube([(-0.5,-0.62,0.2), (-0.45,-0.6,0.5), (-0.52,-0.5,0.8), (-0.4,-0.1,0.95)], r=[0.01,0.022,0.022,0.01]), blend=0.01) | sdf_displace(0.012, "noise", scale=9, seed=4) | sdf_cut(_floor) | to_mesh(voxel=0.02, threshold=0)
_high = _raw | smooth_verts(0.3, 1) | add(_ore | tag("all", "ore"))
  | mat("rock", color="#64605A", roughness=0.93)
  | paint("#ABA196", roughness=0.9, opacity=0.7, mask="up", amount=0.55)
  | paint("#474440", roughness=0.95, opacity=0.5, mask="noise", amount=0.4, scale=0.12)
  | paint("#7F452C", roughness=0.96, opacity=0.6, mask="noise", amount=0.45, scale=0.05, stroke=[(-1,-0.4,0), (0,-0.8,0), (0.9,-0.4,0)], radius=0.35, falloff=1)
  | paint("#C2B9AD", roughness=0.88, opacity=0.4, mask="ridges", width=0.02)
  | paint("#B4603A", metallic=0.7, roughness=0.42, faces="tag:ore")
  | paint("#E5996C", metallic=0.7, roughness=0.36, opacity=0.6, mask="noise", amount=0.4, scale=0.05, faces="tag:ore")
  | paint("#1C1410", roughness=0.97, opacity=0.9, mask="crevices", width=0.04, stroke=vein(0), radius=0.14, falloff=0.4)
_plain = _open | sdf_union(sdf(_ore), blend=0.1) | sdf_cut(_floor) | to_mesh(voxel=0.03, threshold=0)
_cage = _plain | smooth_verts(0.5, 8) | remesh(mode="quad", faces=3500, preserve_sharp=120)
rock = _cage | shrinkwrap(_plain) | smooth_verts(0.4, 3) | smooth() | bake(from=_high, resolution=1024)
features(rock)
```

**Blocks**

- One `convex_hull([...], planar=true)` per block of the drawing. Measure its corners in the front, side and top view and give all corners of one drawn face the same plane. Take the hidden side as the same outline pulled towards the middle.
- **Close the gaps between the blocks in the field:** mesh the blocks grown (`threshold=0.16`), shrink that by a little more (`sdf_offset(-0.2)`) and join it with the blocks. The gaps fill up to a shallow valley, the outer faces stay flat. A large `blend` instead turns the rock into dough.
- **Chips are planes too:** cut corners and stretches of the edges off the block's own point list. Round dabs look like bullet holes, strong dents like meat. Do not run a wide `scrape` along every edge, it takes the edges away.
- Unevenness with `sdf_displace`, cracks as thin tubes with `sdf_cut`, the flat bottom with `sdf_cut(box)`, all in the field. The same steps on the finished mesh are often refused, because the walls of a groove pass through each other.
- **Broken stone** is noise of three sizes on the cutter, then `decimate` to triangles of 5 to 8 cm, then `smooth(22)`. Without the `decimate` the face looks like clay.
- Hairlines are paint with depth: `paint(..., stroke=, radius=, height=-0.003)`. Give them small kinks and thin ends, a straight line looks like a pen.

**A rock that breaks in the game**

- **Split the finished, baked model; do not build it again.** `load` the `.glb` and cut it: the outer faces keep their pixels, so the pieces in place look like the whole rock, and only the new faces are baked.
- **Break along the blocks it was modelled from.** One shape `_off` = the lumps grown by half the seam, with noise. The base is `rock | cut(_off)`; the lumps share `rock | intersect(_off)`, each pair divided by one cutter, once with `cut`, once with `intersect`. Neighbours then own the very same face: no gap, no overlap.
- **Two cutters that run nearly side by side leave shreds.** Let them differ by several cm where they are not meant to cut, and count the loose shells of every piece after each change.
- **`ao_alone=["base", "lump_*"]`,** or every break face is baked black. One collision hull per piece.

**Layered rock: arches, towers, cliff pieces**

- Flat-faced blocks (`convex_hull(..., planar=true)`), cut level into beds, melted with `sdf_union(blend=0.06)`, noise of three sizes, `to_mesh`, `decimate`. A core a little behind the faces closes the joints from inside.
- **It looks like masonry** when many blocks have one size and every bed is cut into its own small cubes. It looks like rock with few large blocks of different height, ledges of 3 to 8 % instead of joints, ONE slanting crack per side, wider feet and tops at different heights. Two cracks that mirror each other look like teeth, two holes side by side like a face.
- **Every piece of a kit uses the same table of bed heights.** The lines then run on from piece to piece and hide the seams.
- Give each piece its own `seed`, or a change to one moves all blocks after it.
- **Run the lowest blocks at least 1 m into the ground.** Blocks that began 0.4 m above it left black gaps, seen only at eye level.
- `decimate` stops at about 5 % of the faces in one step: make the next level from the last one.
- Measure an opening on the collision shape, not on the drawing.

**Veins, ore, crystals: they are inside the rock, and a crack shows them**

- **Never lay a tube on the surface.** It looks like a pipe or a worm, whatever its colour.
- Open the crack: one `sdf_cut(tube)` with its middle below the surface, so that the walls stand steep, and a second one further out, so that no skin of rock stays over it.
- Fill it with broken lumps that are **wider than the crack** and whose tops lie **below its rim**. The rock then draws the outline of the vein. Vary the width, pinch it here and there, let it end thin.
- Where veins meet, let them swell into a cluster of lumps. One single cut stone looks like a gem in a ring.
- Join rock and ore into one mesh (`add(_ore | tag("all", "ore"))`) **before** painting, then paint the ore with `faces="tag:ore"`. The quads run over both, so nothing can float or sink in at a distance.
- A dark contact line (`crevices` along the vein) and a stain on the rock beside it (`stroke=` with a large `radius` and `mask="noise"`) do more than a brighter metal.

**Quads and paint**

- Remesh a calm copy (`_plain`): the open rock with the ore melted in, without cracks and noise. If the remesh or the `shrinkwrap` passes through itself, make the grooves of this copy wider and rounder, or change `faces` by a third.
- `smooth_verts(0.4, 3)` after the `shrinkwrap` opens the last pinched quads.
- Light tops (`mask="up"`), darker sides, thin light edges (`ridges`). Dirt and rust from below as a `stroke` round the foot with `falloff=1`; a limit like `faces="z<17"` leaves a hard line. Put stains where the drawing has them, one dab each, not evenly everywhere.

**What a real one took:** a boulder 1.9 m wide from 13 blocks, 6 veins and 70 traced cracks at `voxel=0.88` cm, a cage of 8,828 quads, a 4096 px bake: 17,822 triangles in one draw call, 155 seconds.

## 7. Creatures That Get Rigged

An animated creature needs edge loops where it bends, and no remesh puts them there. So the order changes: **lay the cage by hand first, and let the same cage carry both meshes.** `cage | subsurf(1)` is the game mesh, `cage | subsurf(3)` or `(4)` is the sculpt, and nothing has to be shrinkwrapped.

```marmor
units("cm")
def rig(p) = p | armature(bones=[("upper", (0,0,40), (0,0,20)), ("lower", (0,0,20), (0,0,0), "upper")], weights="none")
_leg = revolve([(0,0), (4.6,0), (5.4,2), (4.4,8), (4.8,13), (4.6,16), (4.4,18), (4.4,20), (4.4,22), (4.7,24), (6.6,30), (7,35), (5.6,39.4), (0,40)], segs=8)
  | vgroup("upper", expr="clamp(0.5 + (z - 20)/7, 0, 1)") | vgroup("lower", expr="clamp(0.5 - (z - 20)/7, 0, 1)")
def fold(z) = [(4.5*cos(pi*k/8), 4.5*sin(pi*k/8), z + 0.25*sin(k)) for k in range(17)]
def tendon(a) = [(5.4*cos(a), 5.4*sin(a), 23 + 1.5*k, 0.4 + 0.6*sin(pi*(k + 0.5)/9)) for k in range(9)]
_high = _leg | subsurf(4)
  | sculpt([tendon(0.5), tendon(2.4), tendon(4.3)], brush="draw", radius=1.6, strength=0.6)
  | sculpt([fold(17.6), fold(19.2), fold(20.8), fold(22.4)], brush="draw_sharp", direction="subtract", radius=0.8, strength=0.7)
  | smooth(180) | mat("hide", color="#5A3A31", roughness=0.55)
  | paint("#7A5143", mask="noise", scale=4, softness=0.5, opacity=0.7)
  | paint("#1D1210", mask="crevices", width=0.8, opacity=0.9)
  | paint("#A5786A", mask="ridges", width=0.8, opacity=0.5)
leg = _leg | subsurf(1) | smooth() | rig() | bake(from=_high, resolution=1024)
_shell = revolve([(6.6,25), (8,24.6), (8.8,26), (9,31), (8.6,36), (7.6,38.4), (6.4,38.6), (7,36), (7.2,31), (6.8,27), (6.6,25)], segs=8)
_shell_high = _shell | subsurf(4) | smooth() | mat("shell", color="#8F8776", roughness=0.6)
  | paint("#AEA592", mask="noise", scale=9, softness=0.6, opacity=0.7) | paint("#241D18", stroke=[(5.3,-5.6,37), (6.2,-5.3,34), (5.3,-6.4,31), (5.9,-5.9,27)], radius=0.5, falloff=0.6, height=-0.2, snap=true)
shell = _shell | subsurf(1) | smooth() | vgroup("upper") | rig() | bake(from=_shell_high, resolution=512)
game_ready(target_tris=6000, texture_size=1024, name="limb")
```

**The cage**

- Write it with a short script of your own that prints `polyhedron(points, faces, tags=, weights=)`: rings of 8 points along each limb, half the body, then mirrored. Open a hole in the body where a limb starts and bridge its rim to the first ring, so skin and limb are one mesh.
- **Rings at a joint:** four or five close together, turned step by step from one bone's direction to the next like the slices of an orange. Wide spacing elsewhere.
- **Weights go on ring by ring**, by how far the ring is past the joint: 0.9/0.1, 0.65/0.35, 0.35/0.65, 0.1/0.9. `subsurf` blends them. Every point needs at least one bone, and three are enough.
- **Hard shells over a joint** (armour, a gauntlet) end in a rim that turns inwards, with the soft joint coming out of the hole. Cut the rim away on the inside of the bend, or it goes into the next limb.
- **Edges in the drawing are edges in the cage.** A sculpt rounds things off, it does not make a plate crisp. For a folded plate, bend whole rows of the net and lay two rows 0.5 to 1 % of the part apart along the fold. For a limb with hard corners, give the ring its 8 points as four close pairs, not at equal angles.
- **What never bends hangs on one bone,** weight 1: skull, horns, claws, hoofs, spines. They still grow out of the skin (section 8). A part of its own is only what slides over the skin or is separate in nature: sliding shells, teeth, blades. Overlap plates by a third, and push their front edge under the plate before, or skin shows between them.
- Look at the cage in plain grey beside the drawing, from the same four sides, before any sculpting. A wrong outline is quick to fix here and slow to fix after the bake.
- `polyhedron` and `subsurf` do not accept a cage that crosses itself. Look for crossings on `subsurf(1)` and on the sculpt level: some only show there.

**The bones**

- One macro with the whole skeleton, and **the same bones on every part**: `def rig(p) = p | armature(bones=[...], weights="none")`. `game_ready` then keeps one skeleton for all parts and all levels.
- A root on the ground, then hips, spine, chest, neck, head. Name sides `_L` and `_R`. Put each head exactly on the pivot of the joint, not on the skin.
- The order is `cage | subsurf(1) | smooth() | rig() | bake(from=_high)`.

**The sculpt and the paint**

- 200,000 faces is the limit of one part. A body of 2,700 quads takes `subsurf(3)`. A groove needs four faces across it; anything finer turns into a row of worm-like lumps. Cracks, chips and growth lines are paint with depth: `paint(..., stroke=, snap=true, radius=, height=-0.12)`.
- Strokes that make the skin pass through itself are refused as a whole. Try each set alone at 1, 0.75 and 0.5 of its strength and keep the strongest that works, then all sets together; the wide `flatten` strokes give way first.
- Paint strokes count the distance in space, so a thin line along the points of the cage comes out broken. `snap=true` lays it on the surface. Lay parallel strokes closer than `radius`, or a stripe looks like a comb.
- Pale lines along the ridges and rims of a shell do more for a drawn look than any noise: one stroke per ridge, `falloff=0.95`, broken up by a soft `mask="noise"`.
- Take the colours from the drawing with a colour picker, several spots per material, and use the middle one.
- For a quick look, bake only the parts you changed at half `resolution`. Judge the finished look at full size.
- `softness=0.5` on every large `mask="noise"` layer. The default edge is for chipped paint and gives skin camouflage spots.
- Blend the borders of the tags: one stroke along the border ring with `falloff=1` in the colour of the neighbour.

**Hard and soft animals**

- **Hard ones (crawlers, beetles): separate parts on pivots,** no skin. Measure the travel of each joint until one part meets the next and hand these numbers to whoever animates.
- **Write each piece as one formula of two numbers** (round and along), coarse for the game mesh, fine for the bake. Low and high then fit without any fitting, and the next animal of the kind is a new table of measures; a second crawler took 25 minutes from the drawing to the bake.
- **Soft ones (rays, fish): one skin,** `armature(..., weights="none")` and one `vgroup("bone", expr=...)` per bone, as ramps along the wing. Bend it and look at the stretch of the edges; 0.6 to 1.6 was fine to the eye.
- **Size of the pattern:** noise of 5 % of the animal's length looks like rust, 15 to 30 % like skin.
- **An eye is one dark colour and one light dot.** Noise in it reads as dirt.
- **Teeth, thorns, twigs that are parts of their own start on the surface itself.** Calculate the foot with the formula of the surface; a guessed height looks right from one side and floats from the other.
- **Roots and veins on a mound are the surface, lifted along lines,** not tubes: no boolean, and forks cost nothing.

**Test it before you hand it over**

- Bend it before you judge the weights: toes on the wrong bone, a stiff neck and a torn corner of the mouth do not show in the standing pose.
- `target_tris` above the sum of the parts, so that the first level keeps its quads and loops. The report must say the same number twice (`61816 -> 61816 tris`).
- Pose it: jaw open, one step, one extreme bend of every joint. No fold, no shell inside another limb, feet on the ground.
- Write a `RIG.md`: bones with parents, a safe range per joint, what each bone moves.

**What a real one took:** a plated beast 1.8 m long, 29 parts, 52 bones, 2,700 cage faces for the skin and 4,200 for shells, teeth and claws; 23 parts sculpted; levels of 61,816, 30,881 and 12,416 triangles on one skeleton; 6 minutes for the full 4096 px bake on 12 threads, 1 minute for the skin alone at half size.

## 8. Animals: One Body, Fur, Eyes, a Mouth

Section 7 is about bones and weights. This one is about what makes a soft animal look alive: one body from which everything grows, the coat, the ears, the eyes, the mouth. From three furred animals (45 cm to 1.2 m) that were sent back twice: first because they had no mouth, then because the coat was smooth and the ears looked stuck on. **Do all of this in the first round.**

**Work in this order**

1. **Two sheets:** the whole body from four sides, and the head large: eyes, how the ear is attached, nose, open mouth with teeth, horns. No head sheet? Ask for one. The body sheet never shows enough.
2. **Size of the real animal,** written down. The boot or person on a generated sheet is often wrong: an antelope came out 39 cm high at the back, a real one has 90.
3. **The whole animal as one distance field** (`sdf_union` with a `blend`): body, neck, legs, muzzle, and everything that grows out of them, from the ears to the tail and the hoofs. Then shoulder, ribs, thigh, cheekbone and brow as wide, soft swellings in the shape itself. Under fur they show less than you think, so make them clearer than looks right in plain grey.
4. **Mouth, eyelids, bones.** See below. They need loops, so they come before any hair.
5. **Coat:** combed locks, sculpted and baked. Then tufts for the outline.
6. **Test poses:** eating from the ground, one bent step, mouth open, eyes half shut and shut.
7. **Levels, colour versions, pictures.**

### Everything grows out of the body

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
- Shells that slide over each other (beetle, crab, armadillo). Their rims turn in and vanish under the next one (section 7).
- A horn, claw or hoof that needs its own material, breaks off or stays stiff: still **model it in the field with the body,** then give its faces their own paint and the weight 1 on one bone. Split it off only for a game that lets it come off, and then leave the stump.
- Whiskers, lashes and long single hairs.

### Ears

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

### Fur is locks, not noise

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

### Eyes

- **Large and dark looks alive; a bright, thin iris with a small pupil looks frightened.** Pupil about half of the visible eye, a narrow dark brown ring, one small light dot, hardly any white.
- A real eye has a **pointed inner corner** with a dark tear line and a thick dark rim of the lid.
- Short lashes on the upper lid of the main eye only. Long ones make a cartoon.
- **Two bones for each eye,** upper and lower lid, both with their axis through the two corners. Recipe with weights: `marmor-characters`, section 8. The corners weigh 0 and the edges as much as they need to meet: solve that per point, a plain ramp leaves a slit.
- The line where the lids meet lies about a third of the way up from the lower lid. The upper lid does most of the way: 53 and 31 degrees on the antelope.
- Lift the lid until it clears the eyeball open, half shut **and** shut. The outer edge of the lid lies just under the skin of the head, or a ring shows round the eye.
- Several pairs of eyes: every eye gets its bones, not only the first pair.
- Write the angles for "shut" into the `RIG.md`.

### Mouth, nose

- **Every animal that eats needs one that opens,** also when nobody asks for it: lips, a dark hollow, gums, single teeth, a tongue, a `jaw` bone.
- **Model it open and turn the jaw shut** for the rest pose. Both lips then meet exactly, and the inside has skin.
- Round the corner of the mouth. A sharp slot tears when it opens.
- The dark line of the lips begins a little in front of the corner, or a dark patch shows there when the mouth opens. Hair at the corner: compute it in the open form, the closed one smears.
- Teeth start on the gum itself. Grazers have front teeth below and a hard pad above; rodents have long front teeth in both jaws. Look it up for the animal you make.

**Nose:** leather, small cells with grooves (a `voronoi` pattern), darker and smoother than the coat, with real hollows as nostrils.

**Weights:** compare real distances to the bones, not distances divided by the size of the bone. Otherwise the outer toes hang on the wrong leg, and nobody sees it in the standing pose.

### The functions made for animals

Each step above has a function. Points can be read from the reference sheet in pixels; scale the finished parts at the end. Reference: `marmor spec --topic procedural`.

| Step | Function |
|---|---|
| Trunk, neck, legs, toes, tail in one skin | `sdf_cones(ROWS, mirror="x")`, a row is `(x0,y0,z0,r0, x1,y1,z1,r1, blend, squash, 1 or -1 to cut)`. Write the left half only |
| Fins, webs, back plates | `sdf_plates([outlines], t, taper=)`, melted in with `sdf_union(blend=)` |
| Muscles, brow, folds, gills, overlapping plates | `sdf_displace(expr=, bound=)` with `strokes(LIST)`, `bump()`, `table()`, `sum(... for ... in LIST)` |
| A mouth that opens | `sdf_mouth(hinge=, front=, open=, corner=, upper=, lower=)`, last step before `to_mesh`. It is handed over shut, with the weights of the bone `jaw` |
| Eyelids | `eyelids(head, at=, r=, look=, corner=)` and `eyelid_bones(...)` with the same eye. The log names the angle that shuts each |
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

### Levels, colours, pictures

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
| Hair bunches on the shut lid | Long hair near the eye | The shortest hair of the body there |
| Smeared corner of the mouth | Coat computed on the closed mouth | Compute it on the open form |

## 9. When It Does Not Look Right

| Symptom | Cause | Do |
|---|---|---|
| Looks like a pipe with a bark texture | Straight tapers, round profile | Wander, lobes, twist, scars (section 2) |
| Regular ribs all the way up | Cracks at equal angles and full length | Break them up, vary angle and length |
| Saw teeth along a crack | Brush finer than the mesh | `subsurf` once more, or a larger radius |
| `passes through itself` | Noise after the cracks | Noise first |
| `displace` passes through itself after the part was moved | Noise belongs to the place in space, so the folds changed | Another `seed`, or 5 to 10 % less strength; build in full after every move, the quick build does not show it |
| Camouflage spots | `cavities` on a sculpt, or noise with a hard edge | `crevices`, `ridges`; `softness=0.5` |
| Grain runs across a branch | One `stretch` for all limbs | A layer per limb |
| Triangles in no order on the bark | The sculpt itself was simplified | Quads and a bake (section 4) |
| Ore or crystals look laid on top | They stand above the rock | Into an open crack, wider than it, below its rim (section 6) |
| Rock looks like dough or meat | Round brushes, large `blend` | Flat breaks, `blend` near zero (section 6) |
| A band or strap sinks into the bark | It was placed on the smooth radius | Place it from the limb's own point and radius plus the height of the bark |
