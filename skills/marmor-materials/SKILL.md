---
name: marmor-materials
description: Choosing and building physically correct materials in Marmor - about 150 ready ones (metals, stone, wood, cloth, plastics, glass, skin, sci-fi), reference colours and roughness values, true feature sizes, car paint, velvet, brushed metal, glass and liquids, layering, ageing, and look development under several lights. Use when the user asks for a material, a shader, PBR values, a realistic metal, wood, stone, fabric, leather, glass, gold, car paint, a glowing or see-through thing, or says a surface looks like plastic, too clean, too flat, too dark, or the wrong size.
---

# Materials: Pick, Correct, Judge

This skill is about what a surface **is**. How it wears, letters, decals and the bake: `marmor-texturing` skill. Your own pictures on a surface: `marmor-uv` skill. Lists: `marmor spec --topic materials_list` (every material with its size and colours), `--topic painting`, `--topic materials`.

## 1. Order of Work

1. **Name the real thing**, in words a shop would use: not "grey metal" but "zinc-plated sheet, two years outdoors". The words pick the material and its age.
2. **Take the ready material** nearest to it (section 2) and change `color`, `age`, `scale`.
3. **Check it against numbers** (section 3): colour range, metal or not, roughness.
4. **Check the size** of its grain, weave or bricks (section 4).
5. **Add one thing nobody orders:** a repair, a stain under the tap, a polished grip (section 6).
6. **Judge it in three lights** (section 8), never in one.

## 2. The Library

| You need | Look at |
|---|---|
| Structure, machines | `steel`, `stainless_steel`, `cast_iron`, `galvanized_steel`, `painted_steel`, `powder_coat`, `chipped_paint`, `rusted_iron`, `diamond_plate`, `corrugated_metal` |
| Weapons, tools, knives | `gunmetal`, `blackened_steel`, `knurled_steel`, `polymer_grip`, `damascus_steel`, `titanium`, `walnut`, `leather` |
| Jewellery, statues, fittings | `gold`, `silver`, `bronze`, `aged_bronze`, `worn_brass`, `oxidized_copper`, `gem`, `pearl`, `marble`, `onyx` |
| Vehicles | `car_paint`, `chrome`, `tire_rubber`, `tinted_glass`, `vinyl`, `suede`, `carbon_fiber`, `heat_tinted_steel` |
| Buildings, streets | `brick_wall`, `stone_wall`, `concrete`, `cast_concrete`, `plaster`, `old_plaster`, `stucco`, `roof_tiles`, `asphalt`, `cobblestone`, `flagstone`, `parquet`, `ceramic_tiles` |
| Ground | `soil`, `mud`, `sand`, `gravel`, `dry_earth`, `forest_floor`, `snow`, `ice` |
| Furniture, clothes | `oak`, `pine`, `mahogany`, `varnished_wood`, `plywood`, `linen`, `denim`, `wool`, `velvet`, `silk`, `knit`, `leather` |
| Characters, creatures | `skin`, `reptile_scales`, `alien_skin`, `chitin`, `horn`, `bone`, `flesh`, `slime` |
| Science fiction | `sci_fi_panels`, `heat_tiles`, `circuit_board`, `solar_cells`, `energy_core`, `neon`, `screen`, `hologram` |

| Setting | What it does | Tip |
|---|---|---|
| `color=`, `color2=` | Main colour; second colour (mortar, veins, older paint) | The list says what the second one is |
| `age=` | 0 new, 0.5 the material's usual state, 1 a ruin | One number for the whole object keeps parts consistent; then change single parts by 0.1 |
| `scale="real"` | Features at the size they have in life | For everything that shares a scene |
| `grain="x"` | Direction of wood grain, brushing, threads | Along the long side of a board, round a turned part |
| `detail=` | Multiplies the relief | 0.5 for a part seen from far away: less shimmer |
| `variation=` | Multiplies the uneven colour and shine | 1.5 for old, 0.4 for factory-new |
| `seed=` | Another random pattern | One per copy |

```marmor
units("m")
def board(n, y) = box(1.2, 0.14, 0.03) | bevel(all, 0.004, 2) | smart_mat("oak", scale="real", seed=n, age=0.35) | move(0, y, 0.015)
b1 = board(1, -0.1425)
b2 = board(2, 0)
b3 = board(3, 0.1425)
batten = box(0.08, 0.44, 0.025) | bevel(all, 0.003, 2) | smart_mat("oak", scale="real", grain="y", seed=9, age=0.35) | move(0.45, 0, -0.0125)
batten2 = box(0.08, 0.44, 0.025) | bevel(all, 0.003, 2) | smart_mat("oak", scale="real", grain="y", seed=10, age=0.35) | move(-0.45, 0, -0.0125)
bake(resolution=512)
```

Each board has its own `seed` and the battens run across, as a joiner would cut them. One texture over all five would give the trick away at once.

## 3. Numbers That Keep It Honest

**Colour.** Paint chips and photographs contain light and shadow; a base colour does not. Limits for everything that is not bare metal: nothing darker than 30 to 50 and nothing brighter than 240 of 255 on screen. Bare metal: 180 to 255. A black below 30 swallows every highlight and shadow, a white above 240 glows.

| Not metal | `color=` | Metal | `color=` |
|---|---|---|---|
| Charcoal | `#272727` | Iron | `#C5C7C8` |
| Tyre | `#2A2A2A` | Stainless steel | `#D6D1CB` |
| Fresh asphalt | `#3A3938` | Aluminium | `#F5F6F6` |
| Worn asphalt | `#505050` | Chromium | `#C4C5C4` |
| Bare soil | `#656565` as brightness | Titanium | `#C2BBB3` |
| Green grass | `#7E7E7E` as brightness | Nickel | `#D4CDC0` |
| Brick | `#8C5746` | Silver | `#FCFAF5` |
| Cardboard | `#A07E5D` | Gold | `#FFE39D` |
| Terracotta | `#C47F5D` | Copper | `#FAD1C2` |
| Dry sand | `#B1A784` | Brass | `#F5E4AE` |
| Fresh concrete | `#BDBDBD` | Lead | `#CFD1D9` |
| Bone | `#E6E6D5` | Platinum | `#D6D1C9` |
| Porcelain | `#E0E0DD` | | |
| Marble | `#EBE6E1` | | |
| Fresh snow | `#E8E8E8` | | |

- These are measured values of **clean** surfaces. Metal in use is darker, because a film of oxide and grease lies on it. The library's metals already have that; for a table-top photo of new jewellery take the value from the table.
- **Judge brightness by neighbours.** Next to white porcelain, "white" plaster is grey. If two things of the scene swap places in this table, one of them is wrong.

**Metal or not.** `metallic` is 0 or 1. Between them there is nothing in nature, only pixels where both meet, and paint layers do that by themselves. Three things that look like metal and are not: rust, patina, and paint, `metallic=0`. Dirt on metal is not metal either.

**Roughness** decides more than colour what a thing is made of. As a start:

| `roughness` | Things |
|---|---|
| 0 to 0.1 | Glass, water, chrome, polished stone, clear coat |
| 0.15 to 0.3 | Glazed ceramic, glossy plastic, varnish, polished metal in use |
| 0.35 to 0.5 | Semi-gloss paint, machined steel, moulded plastic, skin |
| 0.55 to 0.7 | Soft-touch plastic, worn leather, dry wood, cast iron |
| 0.8 to 1 | Plaster, brick, cloth, soil, rubber with dust |

**No surface has one roughness.** One flat value is what makes a render look like plastic, whatever its colour. Fingers, wiping, water and dust change the shine long before they change the colour. The library's materials vary it; with a plain `mat()`, add it yourself:

```marmor
units("mm")
def shape(x) = box(60, 60, 60) | bevel(all, 5, 4) | smooth(35) | move(x, 0, 30)
flat = shape(-40) | mat("paint", color="#7A2320", roughness=0.35)
alive = shape(40) | mat("paint", color="#7A2320", roughness=0.35)
  | paint(roughness=0.55, mask="noise", amount=0.5, scale=40, softness=0.6)
  | paint(roughness=0.2, mask="ridges", width=6, opacity=0.6)
  | smudges(0.5)
bake(resolution=512)
```

## 4. Size: the Fault Everybody Sees

A viewer cannot say what is wrong, only that the house looks like a toy. It is the size of the bricks.

| Feature | Size in life |
|---|---|
| Brick (UK) and joint | 215 x 102.5 x 65 mm, joint 10 mm |
| Plywood sheet | 2440 x 1220 mm |
| Denim: one twill line | about 1 mm |
| Orange peel in sprayed paint | 2 to 10 mm, a few hundredths of a millimetre high |
| Skin pores | about 0.1 mm wide: a matter of shine, not of colour |

- By default the features grow with the part. That is right for one object in one picture, wrong for a bolt beside a door. **Every part that shares a scene gets `scale="real"`** or one common number. It reads `units()`, so write that line first.
- A wall of real bricks on one baked texture is blurred: 512 px per metre is common for games, a 6 m wall would need 3072 px. Use a repeating sheet: `marmor-environments` skill.
- A model of a thing (toy, miniature, diorama) is the exception: there big grain says "small".

```marmor
units("m")
wall = box(1.6, 0.215, 1.0) | bevel(all, 0.004, 2) | smart_mat("brick_wall", scale="real", age=0.4) | move(0, 0.2, 0.5)
ground = box(2.2, 1.6, 0.08) | bevel(all, 0.006, 2) | smart_mat("flagstone", scale="real", seed=4) | move(0, -0.25, -0.04)
crate = box(0.5, 0.4, 0.35) | bevel(all, 0.006, 2) | smart_mat("pine", scale="real", grain="x", age=0.6) | move(-0.3, -0.35, 0.175)
bake(resolution=512, focus=["wall"], focus_scale=2)
```

## 5. Special Surfaces

`mat()` has the light effects that a base colour and a roughness cannot give. They are written to `.glb` as Khronos extensions; a program that does not know one ignores it and shows the plain material, so choose colours that also work without.

| Surface | How |
|---|---|
| Car paint, varnish, wet stone | `clearcoat=1, clearcoat_roughness=0.03` over a rougher base; ready: `car_paint`, `varnished_wood`, `carbon_fiber` |
| Velvet, wool, peach skin, dust | `sheen="#8899BB", sheen_roughness=0.4`: light at the rim. Keep the base colour dark; ready: `velvet`, `felt` |
| Brushed and turned metal, hair, silk | `anisotropy=0.7, anisotropy_rotation=90`: the highlight stretches across the grooves. On a turned knob the grooves run round |
| Soap, oil film, beetle, tempered steel | `iridescence=1, iridescence_ior=1.4, iridescence_thickness=300`: 200 to 600 nm move through the colours |
| Glass, water | `transmission=1, ior=1.5, roughness=0` (water 1.33, ice 1.31, sapphire 1.77, diamond 2.42) |
| Coloured glass, drinks | leave `color` white and give `thickness=`, `attenuation_color=`, `attenuation_distance=`: thick places get darker, as in life |
| Gems | as glass, plus `dispersion=0.8` for fire, flat facets (no `smooth()`) |
| Lamps, screens | `emissive=colour, emissive_strength=`: about 1 to 3 to look lit and keep its colour, 10 and more to light a photo's surroundings; then it burns out to white, as on film |

**Glass needs two walls.** A bottle is an outside, an inside, and a liquid that is its own part. The liquid stops a hair short of the wall, so the two surfaces never flicker through each other.

```marmor
units("mm")
def shoulder(wide, neck, z, n=14) = [(neck + (wide-neck)*(0.5 + 0.5*cos(pi*i/n)), z + 44*i/n) for i in range(n+1)]
bottle = revolve([(0,0),(34,0),(36.8,1.2),(38,4)] + shoulder(38, 13.5, 116) + [(13.5,196),(0,196)], 96)
  | cut(revolve([(0,5),(31,5),(33.8,6.2),(35,9)] + shoulder(35, 10.5, 115) + [(10.5,198),(0,198)], 96))
  | smooth(35) | mat("glass", color="#FFFFFF", roughness=0, transmission=1, ior=1.52, thickness=3, attenuation_color="#CFE8DC", attenuation_distance=40)
drink = revolve([(0,5.2),(30.8,5.2),(34.8,9.2),(34.8,96),(0,96)], 96) | smooth(35)
  | mat("drink", color="#FFFFFF", roughness=0, transmission=1, ior=1.34, thickness=60, attenuation_color="#C4561A", attenuation_distance=90)
cork = cyl(10.2, 26, 48) | bevel("sharp", 1, 2) | smooth(35) | smart_mat("cork", scale="real") | move(0, 0, 195)
bake(resolution=512, parts=["cork"])
```

`attenuation_distance` is how far light travels before it has the colour: take about the depth of the drink. At a third of that the bottle looks black from above, and only the thin bottom edge glows.

Only the cork is baked. Look at it with `--view iso+photo+light=soft`: the quick preview does not bend light, and glass wants a bright background. A program that does not know transmission shows such glass solid; for those give `alpha=0.3` instead.

## 6. A Material Is a History

Read a real surface from the inside out and lay the paint in that order:

1. **What it is made of:** `smart_mat()` or `mat()`.
2. **How it was made:** casting seams, brush direction, planed boards, orange peel. Fine relief, everywhere.
3. **What the years did:** sun on top, water from above, mud from below. `sun_fade`, `stains`, `moss`, `mud`: large, soft, with a direction.
4. **What people did:** wear where hands, feet and tools go, not on every edge. `edge_wear`, `scratches`, `smudges` with `faces=`.
5. **What happened once:** a repair in the wrong colour, a drip of paint, a sticker half torn off. One or two, at the place the eye rests.

- **Change size at every step.** Large blotches, middle-sized marks, fine grain. A surface where everything has one size looks computer-made, and that holds for film and game work alike.
- **Contrast is a budget.** Spend it on the focal point; keep the rest within a narrow range. If every part has bright chips, none of them is seen.
- **`blend="multiply"`** stains without hiding the grain: tea, oil, varnish, shadows in cloth. Its colour is a factor, so `"#C8B090"` darkens a little. **`flatten=1`** is thick paint that fills the grain below.

```marmor
units("mm")
handle = box(120, 28, 22) | bevel(all, 7, 4) | smooth(35) | tag("x < 5 and x > -45", "grip")
  | smart_mat("walnut", scale="real", grain="x", age=0.3)
  | paint("#8A6A4C", blend="multiply", roughness=0.3, faces="tag:grip", mask="noise", amount=0.7, scale=30, softness=0.8)
  | paint("#C9A227", metallic=0, roughness=0.6, flatten=1, height=0.05, pattern="stripes", scale=130, width=0.05, mapping="box")
  | stains(0.25, color="#3A2A1C")
cap = cyl(11.4, 14, 64, axis="x") | bevel("sharp", 1.2, 3) | smooth(35) | smart_mat("worn_brass", scale="real") | move(67, 0, 0)
bake(resolution=512)
```

The grip is darker and shinier: skin fat polishes wood. That single patch tells how the thing is held.

## 7. Games and Film

| | Game | Film, still picture |
|---|---|---|
| Resolution | From texels per metre and viewing distance: `marmor-game-assets` skill | From the picture: about one texel per pixel at the closest shot |
| Fine relief | In the normal map; `detail=` lower on far things | In the normal map, larger forms in the mesh |
| Number of materials | As few as possible: one baked set per asset | One per substance, named after it |
| Glass | One see-through material, seldom overlapping | Real walls and liquid, section 5 |
| Shadows in the colour | None: the engine lights it. Contact dirt is dirt, not shade | None |
| Special effects | Check that the engine reads the extension; have a plain fallback | All of them |

## 8. Look Development

Judge a material on something simple first, in more than one light. A surface that is right only in one light is wrong.

```marmor
units("m")
def stand(x) = box(0.3, 0.3, 0.05) | bevel(all, 0.008, 3) | add(sphere(0.12, 64, rings=32), at=(0, 0, 0.135)) | smooth(35) | move(x, 0, 0.025)
grey = stand(-0.36) | mat("grey18", color="#777777", roughness=0.9)
test = stand(0) | smart_mat("car_paint", color="#1F4E3D")
mirror = stand(0.36) | mat("chrome", color="#C4C5C4", metallic=1, roughness=0.02)
bake(resolution=512, parts=["test"])
```

The matt grey one (18 % grey) shows the light, the chrome one shows what there is to reflect, and the middle one is your test. A test model needs flat faces for the pattern, a ball for reflections, round edges that wear and hollows that collect dirt; the Marmor cube of the catalogue's pictures has them all in one solid (`assets/materials/marmor-cube.marmor` in the Marmor repository). Take it in three lights:

```bash
marmor render stand.marmor --scene --out studio.png   --view iso+photo --size 1000
marmor render stand.marmor --scene --out sun.png      --view iso+photo+light=sun --size 1000
marmor render stand.marmor --scene --out overcast.png --view iso+photo+light=overcast --size 1000
```

| You see | Cause | Fix |
|---|---|---|
| Looks like plastic | One flat roughness, no bevel | Section 3; `bevel` before painting |
| Clear glass or a glow nearly vanishes | A pale background | `+light=dark` |
| Metal looks black | Nothing to reflect, or colour under 180 | Another light; colours of section 3 |
| Metal looks like grey paint | Roughness over 0.6 | 0.2 to 0.45 |
| Toy-like | Grain or bricks too large | `scale="real"` |
| Noise, shimmer | Grain finer than a pixel or texel | Larger grain, `detail=0.5`, bigger bake |
| Same spots on every copy | Same `seed` | One seed per copy |
| White burns out | Colour over `#F0F0F0` | Down to `#E8E8E8` |
| Black hole | Colour under `#1E1E1E` | Up to `#2A2A2A` |
| Wood grain runs across the board | Longest side is not the grain direction | `grain="x"` |
| Glass looks milky or black | Single sheet, or walls that touch the liquid | Two walls, a gap of 0.2 mm |
| Glow has lost its colour | `emissive_strength` too high | 1 to 3 |

## 9. Before You Hand Over

- Every part has a material with a name that says what it is; no `default`.
- `metallic` is 0 or 1 everywhere; rust, paint and dirt are 0.
- No colour outside 30 to 240, no bare metal below 180, apart from corroded ones.
- Parts of one scene share one scale; bricks, boards and threads measured against section 4.
- Neighbours have different seeds, boards run along their length.
- Seen in studio, sun and overcast light with `+photo`, and once from the back.
- The log has no `not baked yet`.

## Sources

- [Physically Based](https://physicallybased.info/): database of measured material values (colours of section 3).
- [Unreal Engine: Physically Based Materials](https://dev.epicgames.com/documentation/en-us/unreal-engine/physically-based-materials-in-unreal-engine): measured brightness of non-metals, colours of metals.
- [Adobe: The PBR Guide, part 2](https://www.adobe.com/learn/substance-3d-designer/web/the-pbr-guide-part-2): limits for base colours, metal and dirt.
- [glTF extensions by Khronos](https://github.com/KhronosGroup/glTF/tree/main/extensions): clear coat, sheen, anisotropy, iridescence, transmission, volume, dispersion.
- Roughness ranges and feature sizes marked "about" are working values from Marmor's own library, not measurements.
