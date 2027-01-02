---
name: marmor-texturing
description: Painting and baking realistic materials in Marmor - painted metal, rust, dirt, scratches, paint chips, wood, stone, lettering, decals, screens, glass - and turning them into PBR textures. Teaches how strong wear should be, how to match the colours and age of a reference picture, how to get razor-sharp print, how to bake detail from a high model onto a low one, and how to check the result. Use when the user wants a model to look real, used, weathered, rusty, dirty or branded, asks for textures, materials, PBR maps, decals, logos or signs, or says the paint is too rusty, too clean, flat or blurry.
---

# Texturing: Paint, Weather, Bake

Model first, paint second, bake last. Paint is computed in 3D, so nothing needs an unwrap. Option lists: `marmor spec --topic painting`, `--topic baking`, `--topic materials` (MCP: `inspect({topic: "painting"})`).

## 1. Which Way to Texture

| Situation | Use |
|---|---|
| Props, vehicles, machines up to a few metres | Paint, then `bake()` or `game_ready()`: this skill |
| Walls, floors, roofs, anything a player walks along | Repeating textures: `marmor-environments` skill. One baked texture on a building is always blurred |
| The user hands over a picture, a PBR set or a label | `marmor-uv` skill |
| Detail that is too fine for the final mesh | Bake it from a high model, section 6 |

## 2. How Worn? Read the Reference First

The most common mistake is too much damage. Look at the reference and decide, area by area: how much bare metal on the edges, how much rust and where. Then choose:

| Look | `wear` | `rust` | `dirt` | `scratches` | What you see |
|---|---|---|---|---|---|
| Fresh | 0.05 | 0 | 0.1 | 0 | Clean paint, faintly darker in the corners |
| Used | 0.25 | 0.05 | 0.25 | 0.2 | Chipped edges, one or two rust spots |
| Neglected | 0.45 | 0.25 | 0.45 | 0.4 | Bare metal along every edge, rust patches in the open |
| Wreck | 0.8 | 0.7 | 0.7 | 0.6 | More rust than paint |

```marmor
def body(x) = box(1, 0.6, 1) | bevel(all, 0.05, 2) | add(box(0.6, 0.1, 0.6) | bevel(all, 0.03, 2) | move(0, -0.32, 0)) | move(x, 0, 0)
def paintwork(p, w=0.25, r=0.05, d=0.25, s=0.2, n=1) = p | smart_mat("painted_steel", color="#3F6B8A", wear=w, rust=r, dirt=d, scratches=s, seed=n)
fresh = body(-0.6) | paintwork(0.05, 0, 0.1, 0)
used = body(0.6) | paintwork(n=2)
bake(resolution=512)
```

- **Always give the numbers.** Left out, each material uses its own defaults, and those are already worn: `painted_steel` gets bare edges all round.
- **One macro per finish**, as `paintwork` above. A big model then stays consistent, and "less rust" is one change.
- **Vary `seed`** between parts that stand side by side, or they carry the same spots.
- **Colours:** take them from a lit, clean area of the reference as `"#RRGGBB"`. Dirt and occlusion darken paint further, so start slightly lighter than the picture.
- **Rust goes low and where water stands:** sills, wheel arches, under bolts. Give those parts their own, rustier macro call and keep doors and roof almost clean.
- **Bevel hard edges first.** Wear and highlights need a face to sit on.
- `scale=` sets the size of the pattern and defaults to the part's diagonal. Give the same `scale` to parts of very different size, or a small bracket gets tiny grain beside a big door.

## 3. The Materials

There are about 150: `marmor spec --topic materials_list`, with pictures in `docs/reference/materials.md`. Which one is right, and real colours and sizes: `marmor-materials` skill. The ones you need most, and what surprises people:

| Group | Names | Note |
|---|---|---|
| Painted, coated | `painted_steel`, `powder_coat`, `car_paint`, `hard_plastic`, `soft_plastic`, `rubber`, `ceramic` | Take any `color=` |
| Bare metal | `steel`, `brushed_aluminium`, `galvanized_steel`, `blackened_steel`, `chrome`, `worn_brass`, `rusted_iron`, `oxidized_copper` | `rusted_iron` and `oxidized_copper` are mostly corroded by default |
| Stone, ground | `concrete`, `brick`, `granite`, `sandstone`, `cracked_stone`, `mossy_rock`, `soil`, `gravel` | `brick` courses follow `scale` |
| Wood, cloth, other | `oak`, `weathered_wood`, `plywood`, `leather`, `fabric`, `carbon_fiber`, `glass` | `grain="x"` turns grain, brushing and threads |

- **`age=`** sets wear, rust, dirt and scratches together: 0 new, 0.5 usual, 1 a ruin. One value for the whole object, then single strengths where a part differs.
- **`scale="real"`** keeps grain, bricks and threads at the size they have in life, whatever the size of the part.
- **What happened to it** is an op of its own, on any material: `wet(0.6, puddles=0.4)`, `snow`, `frost`, `moss`, `mud(0.5, height=0.3)`, `stains`, `oil`, `soot`, `peel(0.3, reveal="steel")`, `sun_fade`, `smudges`, `cracks`. One or two tell a story; five are noise.

A plain `mat("name", color=, roughness=, metallic=)` also takes every weathering op. That is better than a smart material for flat plastic, screens and light covers.

**Red chips?** `painted_steel` puts a dark red primer around worn edges, and at `wear` up to 0.1 the primer is all you see. For grey steel chips add `| edge_wear(0.08, primer=false)`: it replaces the wear of the material.

## 4. Your Own Layers

Later layers cover earlier ones.

```marmor
_bolt = cyl(0.025, 0.03, segs=6) | rot(90, 0, 0) | tag("all", "bolts")
door = box(1.2, 0.1, 1.6) | bevel(all, 0.02, 2) | mat("paint", color="#C9C2AC", roughness=0.55)
  | add(_bolt, at=[(-0.5, -0.06, 0.7), (0.5, -0.06, 0.7), (-0.5, -0.06, -0.3), (0.5, -0.06, -0.3)])
  | paint("#8E3B2A", mask="bottom", amount=0.25)
  | edge_wear(0.2) | dirt(0.3) | rust(source="tag:bolts", amount=0.5, length=0.35)
  | paint("#26282A", stroke=[(-0.6,-0.05,-0.1), (-0.55,-0.05,-0.08), (-0.6,-0.05,-0.05), (-0.535,-0.05,-0.02), (-0.6,-0.05,0.02), (-0.57,-0.05,0.05), (-0.6,-0.05,0.08)], radius=0.02, falloff=0.1)
  | paint("#A9ABAA", metallic=0.8, roughness=0.35, stroke=[(-0.6,-0.05,-0.09), (-0.565,-0.05,-0.075), (-0.6,-0.05,-0.05), (-0.55,-0.05,-0.02), (-0.6,-0.05,0.015), (-0.585,-0.05,0.045), (-0.6,-0.05,0.07)], radius=0.015, falloff=0.1)
  | decal("hazard_stripes", face="front", position=(0, -0.62), size=(1.0, 0.14), wear=0.3)
  | text_decal("BAY 07", face="front", size=0.14, position=(0, 0.3), color="#33383B", wear=0.2)
bake(resolution=1024)
```

- **Paint chips that look real** are two strokes along the same ragged zigzag: a dark one, then a thinner light grey one on top. `falloff=0.1` gives a hard edge, 1 a soft stain. Hang chips from an edge. Three sharp ones beat an even haze of `edge_wear`.
- **Rust runs** down from bolts, hinges and seams: `rust(source="tag:bolts", length=)`.
- **Rust starts somewhere.** At an edge, a screw, a seam or a chip it is widest and darkest, and it fades away from there. Marks that begin in the open middle of a panel read as brush strokes. Two layers: a soft cloud at the source (opacity 0.35, `falloff=1`), then a few runs of 1 to 3 mm with a dark start. Runs only on steep faces and straight down; a bonnet or a wing top gets the stain at its edge and nothing else. A soft fold between two flat faces of one panel is no edge: a stain there looks as lost as in the middle. Six to eight runs for each side of a machine are enough. On a leaning face leave them out, a truly vertical run looks diagonal there.
- **Rust stops above a warning band.** Soft strokes smear crisp stripes. Short stretched noise at the lower edge of a panel reads as grass.
- **Dirt goes round things:** a stroke of about 1 cm radius along the outline of a plate, along the lower edge, behind an arm. The same stain in the middle of a panel reads as a cloud.
- **Rust that looks sprayed on,** as in most concept drawings, is fine speckle that thickens towards the bottom. Stack layers with a small `scale`; one layer with a large `scale` looks like camouflage:

```marmor
units("cm")
def low_rust(p, n=1) = p | paint("#B8805C", roughness=0.92, opacity=0.35, mask="bottom", amount=0.22)
  | paint("#BE8560", roughness=0.9, opacity=0.45, mask=["bottom","noise"], amount=0.44, scale=0.5, seed=n)
  | paint("#B8744C", roughness=0.92, opacity=0.5, mask=["bottom","not noise"], amount=0.26, scale=0.42, seed=n+2)
  | paint("#9A5535", roughness=0.95, opacity=0.5, mask=["bottom","noise"], amount=0.32, scale=0.5, seed=n+4)
shin = box(20, 18, 34, z0=0) | bevel(all, 1.6, 2) | smart_mat("painted_steel", color="#DAD2C1", wear=0.07) | low_rust()
bake(resolution=1024)
```

- **Steel first, rust second.** Grey steel, with rust only at edges, in the grooves and round the pins (`mask=["edges","noise"]`), reads as an old machine. A brown base with grey on top reads as wood.
- **Speckles on a broad panel** come from noise finer than about 1 cm. For a soft tint towards the lower edge take a `scale` of 3 to 6 cm and `softness=0.7`.
- **Heat tint on a nozzle** is three soft rings: straw near the root, violet, then blue-grey at the rim. Paint them while the nozzle stands on the origin, and move it into place afterwards:

```marmor
units("cm")
def ring(z, r) = [[(r*cos(2*pi*i/32), r*sin(2*pi*i/32), z) for i in range(33)]]
nozzle = revolve([(3.2,0), (3.6,0), (4.2,-3), (5.4,-9), (5.1,-9), (3.9,-3), (3.2,0)], segs=48) | smooth(35)
  | smart_mat("steel", color="#A9AAA8", wear=0.15, rust=0, dirt=0.15)
  | paint("#B89A5E", stroke=ring(-2.5, 4), radius=2.4, falloff=1, opacity=0.55, metallic=0.9, roughness=0.35)
  | paint("#6E5570", stroke=ring(-5, 4.6), radius=2, falloff=1, opacity=0.5, metallic=0.9, roughness=0.35)
  | paint("#4E6078", stroke=ring(-8, 5.2), radius=2.6, falloff=1, opacity=0.6, metallic=0.9, roughness=0.4)
bake(resolution=1024)
```

- **Metal looks like clay until its edges shine.** Grey paint and dirt alone stay flat. Bright edges, dark corners and a breath of brushing on top of clean `steel` were the largest single step towards real on a whole suit of armour:

```marmor
units("cm")
def rub(p, n=1, k=1) = p | paint("#8E8F8D", metallic=0.8, roughness=0.5, opacity=0.18*k, mask="noise", amount=0.42, softness=0.5, scale=1.4, stretch=(1,1,5), seed=n)
  | paint("#E2E3E1", metallic=1, roughness=0.28, opacity=0.8*k, mask="edges", width=0.12)
  | paint("#4A4540", metallic=0.3, roughness=0.75, opacity=0.55, mask="cavities", amount=0.4)
bracket = box(8, 4, 8) | bevel(all, 0.5, 3) | smart_mat("steel", color="#B4B5B3", wear=0.2, rust=0, dirt=0.15, scratches=0.4, detail=0.3, scale=12) | rub(2)
warning = box(8, 1, 3) | bevel(all, 0.2, 2) | move(12, 0, 0) | mat("orange", color="#DE7A3C", roughness=0.6)
  | paint("#2B2825", stroke=[[(12+x-0.9,-0.5,-1.5), (12+x+0.9,-0.5,1.5)] for x in range(-4, 5, 2)], radius=0.5, falloff=0.08)
strap = box(8, 1, 8) | bevel(all, 0.3, 2) | move(24, 0, 0) | smart_mat("canvas", color="#79735C", scale=30)
  | paint("#D8CDB0", stroke=[[(20.6+0.66*i,-0.5,3.2), (21.02+0.66*i,-0.5,3.2)] for i in range(11)], radius=0.055, height=0.02, snap=true)
bake(resolution=1024)
```

- **Grey clouds on metal look like concrete.** The first suspect is the base: `cast_iron` is the rough skin of a casting, and in a light grey it turns to clouds. Frames, rings, discs and buckles are machined, so start from `steel`. The second is a coarse pattern: `variation` above 0.3 with `scale=12` or more, or a noise layer with `scale=4, softness=0.7`. For a clean plate of 10 to 40 cm keep the base calm and let thin, sharp marks tell the story:

```marmor
units("cm")
def plate_metal(p, n=1) = p | smart_mat("cast_iron", color="#B2B2AE", wear=0.3, rust=0, dirt=0.18, scratches=0.9, detail=0.35, variation=0.12, seed=n, scale=5)
  | scratches(20, length=2, width=0.06, reveal="#5E5C58")
  | paint("#3B3733", metallic=0.3, roughness=0.8, opacity=0.5, mask="cavities", amount=0.4)
  | paint("#5A554F", metallic=0.6, roughness=0.6, mask=["edges","noise"], width=0.4, amount=0.35, softness=0.06, scale=0.7, seed=n)
  | paint("#DADCDB", metallic=1, roughness=0.26, opacity=0.75, mask="edges", width=0.12)
def runs(p, x, z) = p | paint("#70462D", metallic=0.1, roughness=0.9, opacity=0.75, mask="noise", amount=0.7, softness=0.4, scale=0.6, radius=0.1, falloff=0.7, snap=true,
    stroke=[[(x-0.2,-1,z), (x-0.16,-1,z-0.6), (x-0.12,-1,z-1.1)], [(x+0.03,-1,z), (x+0.03,-1,z-1.2), (x+0.02,-1,z-2.4)], [(x+0.22,-1,z), (x+0.18,-1,z-0.8), (x+0.13,-1,z-1.5)]])
_bolt = cyl(0.6, 0.6, segs=10) | rot(90, 0, 0)
knee = box(12, 2, 14) | bevel(all, 0.6, 2) | add(_bolt, at=[(-4, -1.1, 4.5), (4, -1.1, 4.5)]) | plate_metal(3) | runs(-4, 3.9) | runs(4, 3.9)
bake(resolution=1024)
```

  Scratches are dark on light metal and light (`#8F9191`) on dark. Rust under a bolt is three thin lines of unequal length, never one block.
- **A flake with a solid edge, for close views.** Bundles of random strokes look hatched from near. Let the depth of the chip wander along the edge (an envelope times a few sines), fill it with rows closer together than the stroke is wide, and draw the bare metal where the depth is one row more. Try the outline in a small drawing first; it saves a bake.
- **Edge wear from the edge mask alone looks like an ink outline,** round every letter and pit as well. `mask=["edges","noise"]`, a width of 0.5 % of the length and `opacity=0.6` break it up.
- **Dirt or oxide from `cavities` puts a ring round every little pit.** On bars, ingots and castings say where water stays instead: `stroke=[paths]` on the floor of the grooves and along the foot, with `mask="noise"` and `falloff=1`. Without `falloff` the patch has the border of a brush.
- **A chip is a bundle of cuts, not a blot.** Noise inside one thick stroke makes shapes that look like handwriting. Paint a brown patch, a smaller one of bare metal inside it, and five to seven thin straight strokes beside them, all in one direction, 2 to 5 cm long on a helmet, `radius=0.075, falloff=0.4`. Put them where something would hit: on edges, beside screws. Rust that ran down gets `stretch=(1,1,4)` in its noise, so it draws lines instead of clouds.
- **Settle texels before paint.** Decide which parts share a picture and how many texels a centimetre gets, then try the paint on one plate at that size. A painted line needs two texels of width or it breaks up.
- **Shadows painted into cloth need a fold under them.** A soft brown stroke in the valley of a real fold makes it deeper; the same stroke on flat cloth is a stain.
- **Judge colour in the photo look.** The plain preview darkens every colour by about a quarter (`#DCCDB0` shows as `#A29883`). Compare the middle value of the same patch in the drawing and in `iso+photo=24`.
- **Small parts need a finer pattern.** The wear of a smart material is sized for things of a metre: on a buckle of 8 cm one blot covers a whole side. Give parts under 20 cm `scale=12` to `22`, and clean hero shells `rust=0`.
- **Warning stripes on a tilted or round part** are one stroke for each stripe (`warning` above, without `snap`). A decal stretches there.
- **Stripes round a collar with corners** climb at 45 degrees on the unrolled wall, with a point at every corner. They run on across the edges and stay sharp on every face (`collar` below).
- **Braided hose, knurled grip:** two crossing stripe layers along the part's own UVs. A `grid` stretches there, because a tube's UVs run from 0 to 1 whatever its length. `n` threads round, `m = length / (2 * pi * r / n) * 0.8` turns along. The path needs evenly spaced points; for a straight grip take a `tube` with a few points, not a `cyl`.

```marmor
units("cm")
def threads(p, n, m, col) = p | paint(col, pattern="stripes", mapping="uv", scale=1/sqrt(n*n+m*m), angle=90-deg(atan2(m, n)), width=0.3, opacity=0.75)
  | paint(col, pattern="stripes", mapping="uv", scale=1/sqrt(n*n+m*m), angle=deg(atan2(m, n))-90, width=0.3, opacity=0.75)
hose = tube([(2.6*i, 0, 4*sin(0.4*i)) for i in range(17)], r=1.1, segs=16) | mat("braid", color="#8B8780", metallic=0.35, roughness=0.5) | threads(12, 66, "#3A3430")
_side = 2 * 8 * sin(pi/8)      # width of one face of the collar: the stripe climbs by as much
collar = cyl(8, 9, segs=8) | rot(0, 0, 22.5) | bevel(all, 0.4, 2) | smart_mat("painted_steel", color="#DE7A3C", wear=0.2, rust=0, dirt=0.2, scale=14)
  | paint("#2B2825", radius=1.05, falloff=0.06, stroke=[[(8*cos(pi*k/4+pi/8), 8*sin(pi*k/4+pi/8), _side*(k-j-1)) for k in range(j, j+4)] for j in range(8)]) | move(20, 0, -16)
bake(resolution=1024)
```

- **Wear from corners, not from masks.** When a script knows the corners of a panel, it can draw along them: press lines 1.3 to 2 cm beside a fold (`radius=0.085, height=-0.05`), rust as three to five lines that start at an edge, chips as five to seven cuts parallel to the fold, long on the edge and shorter further in.
- **Left and right:** mirror the shape, then paint each side with its own marks. A mirrored finished part shows the same chips twice, and that is seen at once from the front.
- **Stitches** are short strokes on the surface: 4 mm long, 2.5 mm apart, 0.5 mm in radius, `height=0.02`, `snap=true` (`strap` above).
- **The edge of a layer** is set by `softness=` on `mask="noise"` and by `falloff=` on a stroke. The other one is refused or does nothing.
- **Printed things are strokes.** Circuit tracks, vias, seams, scales on a dial: `paint(stroke=[path, path], radius=0.115, height=0.02)` with corner points measured on the drawing. A bundle of tracks is one path and copies beside it, so the gaps stay even. A via is three round dots, large to small: ring, metal, hole.
- **Fine mechanics stay clean.** Hinges, pins and finger links get grey paint and a little dirt, no rust: at that size every spot reads as noise.
- **`bottom` is measured on the whole part.** To tint only a nozzle or a foot, paint it before you `add(..., material_mode="transfer")` it.
- **Stains and bands:** `paint(..., mask="bottom")`, `mask="cavities"`, or a list such as `mask=["noise", "not up"]`, which needs all of them.
- **Patterns on round parts** need `mapping="cylindrical"`. On a bent `tube()` (braid, sleeving, knurl) take `mapping="along"`: `scale=` is then one real size round and along, and the pattern closes.
- **Dust and stickers on glass** are ordinary paint: `mat("visor", color="#1F2D33", alpha=0.7) | dust(0.4) | text_decal("O2", size=1)`. A coat with `opacity=0.9` is nearly solid; for a soft tint use `blend="multiply"` or `opacity=0.2`.
- **Signs:** `face=` with a position (right, up) from the middle of that face, or a point (x, y, z) on a round part. The log warns when lettering is wider than its face.
- **Join, then paint**, or paint each piece and join with `add(b, material_mode="transfer")`. A plain `add(b)` gives `b` the paint of the target. A cut made after joining shows the first piece's colour inside every hole, so cut each piece first.
- **At most 8 positions per part:** paint added, part moved, paint added again counts as two. Keep the part still and place the layers instead.

### Patterns that grew: bend, multiply, add

Plain `cells` (Voronoi) is the pattern everybody knows from a thousand procedural textures. It is right for scales, gravel and dried mud. On bark, skin and wood it looks wrong at once, also when it is stretched: every piece is a closed polygon with straight sides. Before you use a pattern for a large form, ask how the real thing came to be.

| Real thing | How it came to be | Pattern |
|---|---|---|
| Bark, wrinkled skin, wind ripples, muscle strands | Pulled in one direction, tears open | `ridges(u, v, ...)`: ridges along v that fork, join and run out |
| Flaking bark, slate, paint in layers | Comes off in sheets | Steps: `s = 4*tiled(...); (floor(s) + smoothstep(0, 0.2, fract(s)))/4` |
| Dried mud, glaze, scales, pebbles | Shrinks or is packed evenly | `cells` |
| Stains, moss, dust | Spreads | `mottle`, `tiled` |

One pattern is never enough. Build the height from four or five:

1. **Bend** the coordinates first with soft noise, so that nothing runs straight: `U = x + 0.16*(tiled(x*1.5, z, 3, 2, 1) - 0.5)`.
2. **Large form:** `PLATE = smoothstep(0.02, 0.4, ridges(U*7, V*5, 14, 10, 2, 0.24) + 0.34*(EDGE - 0.5))`. The added noise makes the rims of the plates rough and the furrows unequal in width.
3. **Add** smaller patterns on top of it: thin ridges, steps of flakes, fibres.
4. **Multiply** what may only happen on the plates with `PLATE`, and breaks with a mask that lets them through here and there: `1 - (1 - CRACK)*MASK`. What is added everywhere also fills the furrows and looks like a print.
5. Use `ridges` at two sizes: few deep furrows (about 5 a metre on a big tree) and many fine ones (12 a metre) that a slow mask makes strong in one place and weak in another. One size alone looks like zebra stripes.
6. Ragged rims sell it: add two noises (6 and 26 a metre) to the ridge before the `smoothstep`, and let the furrow come up gradually. A hard step gives flat black bands.
7. Look at 2 by 2 repeats in grey. If the eye finds one shape again at once, it is too large or too single for the tile.

**Repeats:** formulas in a `tile_sheet` do not close by themselves. `ridges` and `tiled` take the length after which they repeat (`pu`, `pv`, in their own units: frequency times size of the tile, whole numbers). Every pattern in the chain needs it, also the ones that only bend. Round a trunk or a log the same period closes the ring: `ridges(atan2(y, x)*24/6.2832, z*12, 24, 0)` has 24 ridges and no seam.
- **Overlapping plates instead of cells.** Hardened lava, horn and some bark come in plates that wind up with the form. Cut the limb into `N` lanes with `side_u/side_v`, shift every second lane by half a plate, and let each plate rise toward its free edge: `fract(h/step + 0.5*lane)` gives the slope and the overhang. Cells from `cells()` on the same body look like a net.
- **Sawn timber is sculpted too.** Bevels fail on splintered ends. Make the beam as a field with `sdf_displace`: a slow bend, saw marks across the grain 2 to 4 cm apart and half a millimetre deep, split lines along it, and ragged ends by moving the cutting plane with a stretched noise.

### Broken rock, rubble, masonry: `facets()`

Noise gives lumps, `cells()` gives a net. Stone breaks along flat planes. `facets(u, v, LIST)` takes a list of bodies, each the lowest of its own planes, and shows the highest one: a wall of rock as a height map. Write the list with a few lines of Python and a fixed seed.

```python
units("m")
ROCK = [(0, 0, 1.3, 0.9, 0.05, -0.1, 0.20, 0.8, 0.2, 0.55, -0.9, 0.1, 0.60, 0.1, -1.4, 0.70, 0.2, 2.5, 1.10), (1.1, 0.1, 2.1, 0.8, -0.1, 0.05, 0.16, 1.1, 0.3, 0.50, -0.7, -0.2, 0.40, 0, -1.2, 0.50, 0.1, 3, 1.00), (0.2, 0.8, 1.9, 1.5, 0.03, 0.1, 0.24, 0.6, 0.1, 0.60, -0.8, 0.3, 0.70, 0.2, -1.5, 0.60, 0, 2.8, 1.05), (1.7, 0.9, 2.3, 1.9, 0.1, 0.1, 0.18, 1.2, 0, 0.45, -1, 0.2, 0.42, 0, -1.1, 0.60, 0.1, 2.2, 1.10)]
WARP = "0.10*(tiled(x*3, z*3, 6, 6, 4, 3) - 0.5)"
H = "clamp(max(0.03, facets(x + WARP, z + 1.4*WARP, ROCK, 2, 2))/0.3 + 0.10*(tiled(x*20, z*26, 40, 52, 5, 4) - 0.5), 0, 1)"
_rock = box(3, 0.1, 3) | mat("rock", "#8C5A46", 0, 0.85) | paint("#5E3B30", expr="smoothstep(0.35, 0.1, H)") | paint(height=0.3, expr="H")
tile_sheet("rock", "_rock", size=2, resolution=256)     # real work: 5 to 6 m, 2048
wall = box(6, 0.2, 4) | uv_tile("rock")
```

What made our sandstone wall look real, in the order of its effect:

1. **Beds first, blocks second.** A dozen beds of unequal thickness, hard ones standing out 20 to 45 cm, thin soft ones lying back. Blocks side by side with clean upright joints are a brick wall: let them reach over each other by a third, slant their ends, and put a second, lower face behind, so that no gap shows the ground.
2. **Three sizes of faces.** Blocks of 1 to 3 m, flat chunks of 15 to 60 cm (6 cm high), chips of 3 to 13 cm (1 cm high), each with a list of its own, then rough noise. Only large faces look like paper, only noise looks like clay.
3. **Undercut below, ledge above.** A steep plane at the foot of every block and a gentle one on its top. Shade from the height map has to count the sky above more than the ground below.
4. **Bend the whole stack** with two slow noises (30 cm over 3 m), and let some blocks reach over a soft bed. Straight seams show as stripes from far away.
5. **Loose stones** lie in the soft beds and on the ledges. At the rim of its rectangle a stone must lie below the rock behind it, otherwise one sees small boxes.
6. **Cracks are walks, not level lines.** A level line of noise closes into a loop. Walk in steps of 2 to 5 cm that keep their direction, kink, fork now and then, and get thinner to nothing; draw them with `near(LIST)`. Few, thin, mostly along the beds.
7. **Colour stays quiet.** A tint per block (`facet_id`) above 20 % turns the wall into bricks again.

## 5. Sharp Lettering, Screens and Gauges

A decal is as sharp as the baked texture: at 200 px per metre a 2 cm letter is 4 pixels high. Choose by size:

| Print | Use |
|---|---|
| Letters over about 20 pixels high (size x px per metre) | `text_decal` |
| A few small parts that carry print: screen, dial, label | `focus=["screen", "dial"], focus_scale=4` in `bake` or `game_ready`: four times the pixels per metre there |
| Key labels, scale marks, icons that must be razor-sharp | Thin geometry: `text3d` or `extrude2d`, 0.1 to 0.2 mm thick, a hair in front of the surface |
| The user's own artwork | `mat(color_map=, shared=true) \| uv_fit(...)`: `marmor-uv` skill |

```marmor
units("mm")
panel = box(90, 6, 50) | bevel(all, 1, 2) | smart_mat("hard_plastic", color="#3A3E42", wear=0.1, dirt=0.2)
screen = box(50, 1, 24, at=(-14, -3.3, 6)) | mat("screen", color="#0B1512", roughness=0.15)
  | paint("#5BE3A5", emissive="#5BE3A5", pattern="grid", scale=4, width=0.06, opacity=0.35)
  | text_decal("48.2", face="front", size=11, color="#A8FFD2", font="plain")
key = box(16, 3, 10, at=(28, -4, -14)) | bevel(all, 0.8, 2) | smart_mat("soft_plastic", color="#D9D4C5", wear=0.05)
key_print = text3d("PLAY", 3, 0.12) | rot(90, 0, 0) | align(x, center, 28) | align(y, max, -5.53) | align(z, center, -14) | mat("print", color="#2B2B2B")
bake(resolution=512, focus=["screen"], focus_scale=4)
```

**A label without a visible plate:** give one whole flat face to a part of its own (tag the face, `separate("body", by="selection", faces="tag:side", prefix="label")`), with the same material and seed, and put it into `focus=`. The paint is computed in space, so it runs on without a seam, and the border lies on a real edge. A rectangle in the middle of the face shows.

The gap of 0.03 mm behind `key_print` cannot be seen and avoids a failed boolean. For a glowing screen give the bright layers `emissive=`; they come out as an emission map.

- **Will the word fit?** `text_decal` is about 3.8 times its `size` wide for four letters. Measure the free field between ribs, handles and latches first; a baked word under a latch costs a new bake.
- **On a bent sheet** give `face="top"` and a position. With a point a little beside the surface the picture is missing, without a warning.

## 6. Bake

| | `bake()` | `game_ready()` |
|---|---|---|
| Result | The scene with one texture set | The same plus LODs, a collision shape and a report |
| Use for | Pictures, renders, one level | Anything that goes into an engine: `marmor-game-assets` skill |

Either one is the **last** statement. Until then previews show plain colours and the log says `paint on ... is not baked yet`. An edit to the shape after the bake keeps the old picture.

- **Work small, finish large.** `--draft` (MCP: `draft: true`) keeps every texture at 512 px without touching the script. The final 2048 or 4096 px bake runs once.
- **How large?** Look at `px per unit` in the `bake:` line. In a game sharpness starts at `935 / (pixels per metre)` metres: 300 px per m is fine for a car seen from 3 m, not for a radio in the player's hands.
- **`ao_distance=`** is how far one surface shades another. Set about 0.25 m for car interiors, or they turn black.
- **`ao_pose=`** measures shade in another pose: `"open:0.5"` is the clip `open` at half a second, `"jawOpen"` a shape key. For whatever opens in the game: doors, drawers, hatches, mouths. Baked shut, their insides stay black. A list keeps the lightest value of all its poses: `ao_pose=["rest", "bend:1"]` for a figure, so that neither a strap at rest nor the calf in the hollow of a bent knee leaves a black patch.
- **`cage=`** is how far the bake looks for a surface. With layers close behind each other (lettering, panels over a shell) use 0.004 m, or a part shows the colour of what lies behind it.

- **A part that no `mat` or `paint` reaches is baked in the default grey** (199, 204, 214), without a warning. Look for that colour after the bake: a yellow gland had become a grey egg.
- **A soft fold is no edge.** Rust and chips belong on rims, corners and seams; on the fold between two flat faces of one panel they read as floating dirt.
- **A decal on a bent sheet** wants `face="top"` and a place (right, up). With a point a little beside the surface the picture is missing, without a warning.
- **A stroke along a sculpted groove** has to be computed on the same points as the groove. From a coarser grid it dives in and out and becomes a row of dots.
- **Foil:** a fine mesh with triangle waves in several directions (flat faces, sharp folds) and a plain metal at roughness 0.3. Rounded ridges look like stone.
- **Bags and cloth:** a loft of rings with the creases in it, dense, baked down. Creases narrower than the distance of the rings turn jagged. Straps are strips laid on top, not cut out of a grown skin.

**From high to low:** paint and model the detail on one mesh, then read it onto a simple one in the same place.

```marmor
high = box(2, 0.3, 1.4) | bevel(all, 0.05, 3) | cut(box(0.8, 0.1, 0.6), at=(0, -0.15, 0)) | bevel("sharp", 0.015, 2)
  | cut(cyl(0.03, 0.06) | rot(90, 0, 0), at=[(-0.8, -0.15, 0.5), (0.8, -0.15, 0.5), (-0.8, -0.15, -0.5), (0.8, -0.15, -0.5)])
  | smart_mat("painted_steel", color="#7A4B2C", wear=0.25, rust=0.1, dirt=0.3)
low = box(2, 0.3, 1.4) | bevel(all, 0.05, 1) | smooth() | bake(from=high, resolution=1024, uv="unwrap")
del("high")
```

In the `bake:` line, `covering` should be over 45 %; `uv="unwrap"` makes new UVs when the simple shape brought poor ones. Holes and grooves survive as shading. The outline does not, so keep in the low mesh what shows against the sky. How to make the low mesh: `marmor-topology` skill.

## 7. Glass, Light and Liquid

- **Glass** keeps its own material and is not baked: `mat("glass", color=(0.8, 0.9, 0.95), alpha=0.25, roughness=0.05)`, or `transmission=0.9, ior=1.5` for renderers that bend light. It casts no shade on what is behind it.
- **Used glass needs a picture.** A visor or windscreen in one even tint looks like a black hole. Draw a colour picture with the opacity in its A channel and lay it on from the front: `uv_project("view", view="front") | mat("visor", color_map="visor_c.png", normal_map="visor_n.png", roughness=0.07, alpha_mode="blend")`. What to draw: lighter sky colour at the top, dark middle, warm ground light at the bottom, a rim of dust 1 to 2 cm wide along the frame, about 40 hair-thin scratches. Opacity 0.7 in the middle, 0.9 in the dust. Choose the colours a step lighter and greyer than the drawing shows them, because the dark room behind the glass pulls them down. Measure the width of the dust on the curved glass, not in the picture, or it grows into a wide patch at the sides. Leave `transmission` out when the model goes to Unity: plain opacity draws the same everywhere.
- **A screen looks milky** when its cover glass is light: a white pane at `alpha=0.16` lays 16 % white over the picture. Take near black (`#0B1214`, alpha 0.1), with the picture under it at roughness 0.35.
- **Liquid** is a part of its own, slightly smaller than the inside of the vessel.
- **Lamps:** `mat("lamp", color=, emissive=, emissive_strength=3)`. They glow and light nothing; the engine needs a real light there. A lamp that is on has a near-white core over most of the glass and colour only at the rim; one flat light blue looks like a sticker.
- **A lamp behind glass is two parts from the start:** a bright core and a clear cover with `transmission`. One glowing dome looks like painted plastic, and after the bake it is too late.
- Model what is behind the glass. An empty dark box behind a windscreen is what makes a model look fake.

## 8. Check It

1. **One large picture**, `--view iso --size 1024` (MCP: `view: "iso", size: 1024`), next to the reference. The four-view preview is too small for texture. Compare: overall brightness, amount of rust, where it sits, lettering. Settle colours with numbers: the median of a small patch on the sheet and on a `photo` picture of the same scale. Dark greys come out at about 0.8 of the painted value, so paint `#58585C` for a `#4A4A4E`.
2. **The part people look at most**, from close by: `marmor render --scene --eye 0,-1.2,1.4 --look 0,0,1.2 --size 1280x720 --out close.png model.marmor`. The same with `--mode blur` colours every pixel: green is sharp, red is blurred.
3. **The log:** `not baked yet`, `wider than its face` and `do not fit` are real faults.
4. `mesh_maps(show="curvature")` in a copy of the script shows where wear will settle; `show="ao"` shows where dirt will.

| You see | Cause | Fix |
|---|---|---|
| Plain colours, no wear | No bake | `bake()` as last statement |
| Everything looks like scrap | Strengths over 0.5, or defaults | Numbers from section 2 |
| Wear only on some edges | Those edges are not bevelled | `bevel` before painting |
| One bare patch or smear covers half of a tiny part | Wear has a natural size, and a part of a few millimetres is smaller than one spot of it | `age=0` on parts under about 5 mm, colour from `paint` |
| Same spots on neighbours | Same `seed` | One seed per part |
| Colour of the part behind shines through | Search distance too long | `cage=0.004` |
| Black interior | Occlusion reaches too far | `ao_distance=0.25` |
| Black behind a door or in a mouth once it opens | Shade was measured with it shut | `ao_pose="open:0.5"` |
| Lettering is mush | Too few pixels | Section 5 |
| Bright dashes on the narrow chamfers of rings, caps and gauges after `game_ready` | The part is sharp from 30 degrees, the baked model blends up to about 45, and the chamfer has too few texels to make up for it | `smooth(44)` on the part before the bake |
| A joined piece lost its colour | Plain `add` | `material_mode="transfer"` |
| `islands do not fit` | Thousands of tiny parts | A larger texture, even for a draft |
