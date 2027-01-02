---
name: marmor-organic
description: The step-by-step workflow for organic objects in Marmor - trees, trunks, bark, roots, leaves, fruit, plants, creatures, bones, horns, rocks, ore, soil - anything that grew or eroded instead of being machined. Block out, sculpt a dense mesh with brush strokes, rebuild clean quads, bake the sculpt onto them, with a check after every step and a table that adapts the steps to the object. Also creatures that get rigged: hand-laid cage, weights, one skeleton. The body, fur, eyes and mouth of an animal are in marmor-animals. Use when the object is organic or natural, when a model looks too smooth, too regular or like plastic, or when the user asks to sculpt or rig a creature.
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
| 7. Add the thin parts | Plants: leaves, twigs, stalks, rootlets as separate light parts. Animals: only eyes, teeth, tongue; everything else is already in the block-out (`marmor-animals`) | Their feet disappear in the bigger limb |
| 8. Export and show | `game_ready(...)` for a game asset | You have looked at the model, a close-up, and the close-up again with `+wire` |

Steps 2 and 3 decide the result. If the grey close-up looks like a smooth pipe or a melted candle, no texture will save it: go back. Keep the picture of every step, so the user can see how it got there and choose an earlier one.

**Adapt it to the object:**

| Object | Block out | Sculpt | Paint |
|---|---|---|---|
| Tree, trunk, root, horn | Lobed, twisted sweeps melted together | Long cracks along the limb, plates between them, ringed knots | Grain along each limb, dark crevices |
| Rock, ore, cliff | Hulls with flat faces, the gaps closed in the field (section 6) | Corners broken off along planes, a few cracks, fine noise. Ore goes inside the cracks | Light tops and edges, dark sides, dirt from below |
| Creature, hand, bone that stands still | Limbs and joints as sweeps and balls, a larger `blend` | Muscles with `clay_strips`, folds with `crease`, soft `smooth` passes | Large soft patches (`softness=0.5`), darker folds, no grain |
| Creature or character that gets animated | A cage laid by hand, with loops at the joints (section 7) | On the same cage, subdivided further | The same |
| Animal with fur | Body, muzzle and ears in one field (`marmor-animals`) | Combed locks, no noise | Colour lock by lock, dark leather nose |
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
- **A chain of cones (`sdf_cones`) wants a small `blend`**, about a tenth of the radius or less. With more, every joint of the chain swells and the strand looks like a string of beads. Use many short segments along a smooth curve instead.
- **Strands must begin and end inside another strand.** An end that hangs in the open stays as a blunt stub, even when its radius is small.
- **One body too large for one texture:** keep one field and mesh it in pieces, each with its own texture. Let both pieces run past the border and let each sink below the other over that length: `sdf_displace(expr="-d*smoothstep(-o, o, z - zc)")` for the lower one, the same with `smoothstep(o, -o, z - zc)` for the upper one, cut `o` beyond the border. The two surfaces then cross at a flat angle. A lip or a groove at the border always shows as a dark crack. Write all patterns in the coordinates of the whole, so that they run on across the border.
- **A light mesh to walk on** comes from the same cones: only those thicker than what a player can touch, `to_mesh` with a coarse voxel, no relief. Two walls closer than the voxel merge or cross; make the voxel smaller than the narrowest gap.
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

- **Bark, fur and fibres that follow every limb:** give `near`, `along`, `side_u` and `side_v` one list of the middle lines of all limbs, with a way that runs on over each limb (rows of 10 numbers). `mottle(side_u(L)*6, side_v(L)*6, along(L)*0.5)` is then a lengthwise fold on a root, a trunk and a level branch alike. A pattern in `x y z` with a small factor at `z` runs across level branches.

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

**What grows out of soil or stone is one body with it.** A nest, a root net, an ore vein: put the hill (`sdf(load(...))` or hulls), the roots (`sdf_cones`) and the flesh round an opening into one field with `blend` 0.04 to 0.08, then cut the holes. Grips that hold something hard (bones, teeth, plates) are cones that run over the gap between two pieces; the pieces stay separate parts. Paint such a body from outside to inside: first the soil, then the wide stained ring, then the flesh, or the ring covers the flesh.

- A stroke in `paint` measures from its line. After `blend` and `sdf_displace` the skin lies further out than the cone, so paint with `radius` = cone radius + blend/2 + relief. Too small a radius shows as scattered spots.
- Ribs in a tunnel, claw marks in sand: `sdf_displace(expr=)` with a mask, for example `exp(-(u/0.75)**4)`, times `max(0, sin(...))**2`. A mask along one axis reaches to the far side of the body: close it at both ends.
- **Large body with thin or small parts** (fins, vents, bristles, plates of bark): `to_mesh(voxel=0.08, detail=0.02)`. The mesh adapts by itself: large faces on calm skin, small ones where the shape bends. Take a voxel of about four times the detail, and a detail of about half the thinnest wall. A torn rim means that the wall is thinner than the detail, often because the relief of `sdf_displace` eats it away: fade the relief out on thin parts (multiply it by a named step that is 0 on the fin). Bodies of `sdf_cones` and `sdf_plates` only.
- `to_mesh` names the smallest voxel that is allowed. For something wide and flat with small parts on it, mesh the small parts on their own.
- A script part without a leading `_` is exported. Name helper bodies `_hill`, or an uncoloured twin lies inside the model.

**Blocks**

- One `convex_hull([...], planar=true)` per block of the drawing. Measure its corners in the front, side and top view and give all corners of one drawn face the same plane. Take the hidden side as the same outline pulled towards the middle.
- **Close the gaps between the blocks in the field:** mesh the blocks grown (`threshold=0.16`), shrink that by a little more (`sdf_offset(-0.2)`) and join it with the blocks. The gaps fill up to a shallow valley, the outer faces stay flat. A large `blend` instead turns the rock into dough.
- **Or the whole rock as one field:** `sdf_hulls([[corners], ...], round=)` takes all blocks at once, melts them with `sdf_cones` (icicles, drips) and gets its relief from `sdf_displace`. Sort the blocks into two or three calls joined with a small `blend`: blocks of one call keep a crease, blocks of different calls melt.
- **Round boulders and lumps with flat breaks:** cut a ball by 20 to 40 random planes and give the corners that are left to `sdf_hulls`. The hull of points *on* a ball has only triangles, and it looks like a low-poly diamond. For long stones cut a stretched box: two long faces, chipped corners.
- **Cells that touch leave slits.** A cap, a shell or a wall made of many hulls side by side closes only when each cell reaches over its neighbour, sideways and lengthwise, by a tenth to a quarter of its width. `round` has to stay below half of the thinnest cell.
- **Loose crumbs** that `sdf_displace` breaks off: `to_mesh(voxel=, crumbs=)`, with or without `detail=`, drops every piece smaller than `crumbs`.
- **Broken slabs** (asphalt, concrete, ice sheets): an extruded outline with a bevel looks like a tile. Sculpt the slab lying flat from two or three outlines of different size that overlap deeply in height, so that the top has broken off further in than the middle; layers that only touch leave hollow spots under `sdf_displace`. Give the side strong relief with stones and the top weak relief, mixed by height in one formula. Turn and place the slab after `to_mesh`, paint with the slab's own axes, and bake on a few hundred triangles each. Make each slab a second time without the cracks and with half the side relief, and name that one in `game_ready(stand_in=[("slab", "slab_plain")])`: cracks belong into the textures, a light mesh that follows them gets dark spikes. When `to_mesh` says that the surface passes through itself, weaken the relief or take a smaller voxel.
- **Broken faces by formula:** `cells` splits space into pieces and `cell_id` tilts each one: `((c - 0.5) + 0.5*sin((u*sin(c*91) + v*cos(c*57) + z*sin(c*23))/w + c*40))*smoothstep(0, 0.18, cells(..))`. That gives large flat breaks with edges between them instead of the soft dents of noise.
- **Rock in layers:** noise of the height alone, `noise(0.3, 0.7, zb/0.28)`, with `zb` = z plus a slow noise. Use it for the relief and for the colour, so that each ledge has its own band. Fade it out on faces that look up or down. Flat ledges stacked from `sdf_plates(..., t) | sdf_offset(r)` work too; `r` gives the rims their roundness. Keep `taper` small: it adds thickness for each unit inwards.
- **Basalt columns:** outlines from Voronoi cells, each column a pile of drums, and a thinner core inside so that no gap shows through. Craters and vents are rings of cones.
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
- **Ends that fit by formula:** multiply everything that moves the face by a factor that is 0 at both ends, `EN = max(0, 1 - (x/half)**2)`, and let what is left depend on the height alone. Cut the ends with `sdf_intersect(sdf_hulls([[corners of a box]]))`; `sdf(box(...))` is refused together with `to_mesh(detail=)`.
- **Hollows of a slot canyon:** `1 - sqrt(sin(u)**2 + 0.012)` along lines that lean and wander gives round hollows with thin edges between them. Plain `sin` gives waves of cloth.
- **A formula in the field knows no normals.** `nx ny nz` work in `paint`, not in `sdf_displace`. Keep two versions of a mask that needs them.
- **Cones and `near` order their numbers differently:** `sdf_cones` wants x, y, z, r for each end, `near` both points first and then both radii.
- **A cave or dome from a few huge blocks looks like a heap of boulders.** Build one body from rings of thick cones with a wide `blend`, cut the room out, and bring the broken faces in with `cells`. Add icicles after the cut, or the cut removes them.
- **Relief must be wider than the mesh can carry.** The shortest wave of a displacement needs at least four times `detail`. Count the octaves: `mottle(x*f, .., octaves)` has waves as short as `1 / (f * 2**(octaves - 1))`. Finer relief tears the surface into grit, and `game_ready` then stops with thousands of UV islands. Put the fine part into `paint(height=)`.
- **Keep one body below about 750,000 triangles.** `--strict` cannot check much more, and one part may not pass 1,000,000. Triangles go with `1 / detail**2`: a quarter more `detail` takes a third of them away. On a rock whose whole surface is rough, adaptive detail saves nothing, so choose `detail` by area.
- **`sdf_plates` wants flat outlines.** Split a bent four-cornered piece of a leaf into two triangles.
- **Hexagon cells with a dark seam round each look like a turtle shell.** For ice and rock make the cells two to three times larger, let them fade over half their width, and lower the step between them.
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

**Whole families of stones by formula**

- `convex_hull` of the corners that 14 to 16 random planes cut out of a ball gives a believable broken block; 30 planes and `sdf_offset` a round pebble. Join a few with `sdf_union(blend=)`, then two or three sizes of `abs(noise(...))` with `sdf_displace(expr=)`.
- **Any shape one can write down:** `sdf_displace(expr="...; t = max(...); d - t", bound=B)` turns the field into the formula `t` (solid where `t < 0`). `B` has to cover the largest `|d - t|`, and the grid grows by it: put `sdf_intersect(sdf(box(...)))` behind it, that shrinks the grid to the box again. Pools with a rim, basalt columns, shells and icicles come from one line each.
- Cut the flat foot in the field (`sdf_cut(box)`), not on the mesh. Let every stone reach 0.2 to 1 m under its pivot.
- **`ao` in a paint formula is the shade itself: high = deep in a corner.** `smoothstep(0.32, 0.8, ao)` darkens the cracks; the other way round it paints the open faces.
- Pebbles, crumbs and grains: `cells(...)` grows from 0 at the border of a cell to its middle, so a pebble is `smoothstep(0.16, 0.28, cells(P))*smoothstep(0.86, 0.90, cell_id(P))`. The opposite, high at the border, paints a net over the whole ground.
- Cracks and veins: `cells(...)` is 0 in the groove and follows edges like real cracks. For bark and wrinkles use `ridges` instead (marmor-texturing, "Patterns that grew"); cells there look like a Voronoi print. `abs(mottle(...) - 0.5) < small` makes closed loops that look like a drawn frame; for a vein take a tilted plane with noise, `abs((0.55*x+0.8*z)/s - 0.3 + 0.16*noise(...))`, times a `mottle` that breaks it.
- Ice: dark blue in the depth, pale edges, a white crust on top (`nz`). Lava: glow only in the cracks and only near the ground. Lime stone: thin level rings (`sin(z/0.016 + 6*noise)`), ochre streaks that run down.
- Helpers (`half`, `body`) stay in the scene and are baked too: `del("half")` before `game_ready`, one name for each `del`.
- Shells and other thin walls need a larger `cage=` in `game_ready`, or the bake reads the other side.

**A rock that looks real and not cut from cardboard**

- Three sizes of broken faces, each from `cells`: every cell gets its own level and its own tilt (`cell_id`), so neighbours stand at different depths. Large 1.1 m, middle 0.4 m, both in the field; the small net of 0.15 m only as half-strength relief in the paint, or it looks like paving.
- Layers: `t = z/0.42 + tilt + noise`, `f = t - floor(t)`; the rock stands out a little above each crack. Break the crack with a `mottle` that changes from layer to layer, or it runs round like a thread.
- Every jump in height is at least one voxel wide (`smoothstep`, no hard step). Hard steps give splinters and "surface passes through itself". A slender tower needs a solid core of its own.
- **Skin from bottom to top:** dark, wet foot with weed; barnacles in a belt round the water line (small cones with a hole, only where a second `mottle` allows them); pale dust and lichen above. The border between the belts wanders with noise.
- Lichen is dull and broken up by a finer `mottle` (weight about 0.5). A flat, bright patch with a hard edge looks like spilt paint.
- Granite: speckles of 2 cm with weak contrast (0.4). Strong contrast looks like camouflage. One thick vein, one thin one that is not parallel to it.

**What a real one took:** a boulder 1.9 m wide from 13 blocks, 6 veins and 70 traced cracks at `voxel=0.88` cm, a cage of 8,828 quads, a 4096 px bake: 17,822 triangles in one draw call, 155 seconds.

### Cracks, Layers and Snow That Look Real

- **Cracks are planes, not cell borders.** `cells()` draws a net of closed rings. A crack in ice or stone is a nearly flat plane that bends a little and runs out: `smoothstep(w, 0.3*w, p/3.1416*abs(sin((x*a + y*b + z*c + 0.3*mottle(x, y, z, 7, 3))*3.1416/p)))*smoothstep(0.48, 0.58, mottle(x/2, y/2, z/2, 107, 2))`. `(a, b, c)` is the direction, `w` the width, `p` the distance to the next crack of the same family. Add 7 to 11 families with random directions and their own seeds, and take `min(1, sum)`. In ice give each a faint wide halo of the same planes.
- **Width of a crack:** about 1 cm on a block of 3 m, and never under two texels. Wide and soft reads as a smear.
- **Deep narrow grooves belong into the texture.** Dripstone, bark and folds with grooves deeper than they are wide fall apart into splinters when `game_ready` takes them to a few thousand triangles. Keep only the round, wide half of the depth in `sdf_displace`, and put the rest into `paint(height=)`. The same number of triangles then gives round columns.
- **Layers of dust are uneven.** Let the thickness of each layer come from a stretched `mottle` minus a limit, so that it swells, thins and breaks off, and lay one hair line beside it.
- **Snow and moss lie on top with a precise edge.** A step of 0.03 instead of 0.3, with noise of 5 cm and 2 cm added to the value before the step, and a little `height`. A wide step looks like fog on the stone.
- **Melted ripples:** `1 - ridges(z/0.2, x/0.55)` on a broad block. On a thin spike the same ripples run round it and make a screw: lower them to a tenth there.

### Pores, Cups and Feelers on One Body

A body with hundreds of small holes or hairs looks right before the reduction and full of splinters after it: every hole needs its own ring of triangles, and thin plates break open.

- **Small holes are relief.** Do not cut them. Keep the cutters as a field and paint them: `PO = "smoothstep(0.004, -0.003, at(_holes))"`, then `paint("#38101A", roughness=0.8, height=-0.014, expr="PO")`, and a pale rim with `smoothstep(0.012, 0.004, at(_holes))*(1 - PO)`. Cut only what shows the sky or is larger than about a tenth of the body.
- **High walls** (maze corals, folds) are half shape, half relief: `sdf_displace` for the soft half, `paint(height=)` for the edge.
- **Thin plates** need two voxels of thickness and no holes near the rim.
- **Feelers:** fewer and thicker than in nature, radius at least one voxel (`detail=`), 30 to 50 triangles each in `target_tris`. Let the paint mask reach past their ends, or the tips keep the colour of the body.
- **Cups in rows round a finger, a stalk or a tentacle** follow the limb. Rows with a way (`x0,y0,z0, x1,y1,z1, r0,r1, way0,way1`, way in metres), 14 cups round, one row every 0.0215:

```text
AL = "along(FINGERS)/0.0215"
CE = "2*hypot(fract(atan2(side_v(FINGERS), side_u(FINGERS))/6.2831853*14 + fract(0.5*floor(AL))) - 0.5, (fract(AL) - 0.5)*0.9)"
```

  `CE` is 0 in the middle of a cup and 1 at its rim; the half step in every second row sets them like a honeycomb. This looks grown, `cells()` looks like a broken plate. Use `cells()` only for fine veins of leaves and for grains.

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
- **What never bends hangs on one bone,** weight 1: skull, horns, claws, hoofs, spines. They still grow out of the skin (`marmor-animals`). A part of its own is only what slides over the skin or is separate in nature: sliding shells, teeth, blades. Overlap plates by a third, and push their front edge under the plate before, or skin shows between them.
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

## 8. When It Does Not Look Right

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
