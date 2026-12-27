# Materials

146 materials for [`smart_mat("name")`](language-and-formats.md#painting), photographed with `--view iso+photo` as they are, without any setting (clear and glowing ones with `+light=dark`). The same list as text: `marmor spec --topic materials_list`. Which one to take, and how to make it look right: the [`marmor-materials`](../../skills/marmor-materials/SKILL.md) skill.

```text
door = box(0.9, 0.05, 2.1) | bevel(all, 0.004, 2) | smart_mat("oak", color="#8A6239", age=0.3, scale="real")
bake(resolution=2048)
```

- `color=` changes the main colour, `color2=` the second one where the table names it. `age=0` is new, 0.5 usual, 1 a ruin.
- **Size** is the diagonal of an object on which the features have the size they have in life. By default they grow and shrink with the part; `scale="real"` keeps them true.
- Glass, liquids, gems and lamps are drawn from their values and are never baked.

![The Marmor cube](../../assets/materials/marmor-cube.png)

All of them sit on the Marmor cube, our logo as a model ([`marmor-cube.marmor`](../../assets/materials/marmor-cube.marmor)): flat faces for the pattern, a ball for reflections, round edges that wear and hollows that collect dirt. To see a material of your own on it, add two lines to that script: `marmor_cube = marmor_cube | smart_mat("oak", age=0.6)` and `bake(resolution=1024)`.

This page is written by `scripts/material_catalogue.py`.


## Metal

![metal](../../assets/materials/metal.jpg)

| Name | What it is | Size |
|---|---|---|
| `steel` | Clean machined steel | 0.5 m |
| `stainless_steel` | Fine brushed kitchen and medical steel; grain= sets the direction | 0.6 m |
| `brushed_aluminium` | Brushed sheet, grain along x | 0.4 m |
| `galvanized_steel` | Zinc spangle of ducts and lamp posts | 0.8 m |
| `blackened_steel` | Dark oiled steel of tools and hinges | 0.5 m |
| `gunmetal` | Phosphate finish of firearms, steel at the edges | 0.4 m |
| `cast_iron` | Dark, rough sand-cast skin | 0.6 m |
| `rusted_iron` | Iron eaten by rust; rust= sets how far | 0.8 m |
| `heat_tinted_steel` | Straw, purple and blue temper colours of exhausts and welds | 0.4 m |
| `damascus_steel` | Etched pattern-welded blade steel | 0.25 m |
| `knurled_steel` | Diamond knurling for grips and knobs | 0.12 m |
| `hammered_metal` | Planished sheet with round hammer marks | 0.4 m |
| `diamond_plate` | Raised tread bars of ramps and truck beds | 1.5 m |
| `corrugated_metal` | Roofing and container sheet; the ribs run up | 3.0 m |
| `chrome` | Polished chrome plating | 0.3 m |
| `mirror` | Silvered mirror | 0.8 m |
| `copper` | Clean copper, slightly dulled | 0.4 m |
| `oxidized_copper` | Green patina of roofs and statues | 1.0 m |
| `worn_brass` | Handled brass, dark in the corners | 0.3 m |
| `bronze` | Warm brown bronze | 0.4 m |
| `aged_bronze` | Statue bronze: brown skin, green runs, bright worn edges | 1.5 m |
| `gold` | Polished gold | 0.1 m |
| `silver` | Silver with a breath of tarnish | 0.15 m |
| `titanium` | Bead-blasted titanium | 0.4 m |
| `lead` | Soft dull lead | 0.5 m |
| `anodized_aluminium` | Dyed aluminium of bikes and flashlights; color= is the dye | 0.3 m |
| `foil` | Crumpled metal foil, gold as on spacecraft | 0.6 m |

## Painted metal

![painted metal](../../assets/materials/painted-metal.jpg)

| Name | What it is | Size |
|---|---|---|
| `painted_steel` | Industrial enamel over primer, chipped at the edges | 1.5 m |
| `car_paint` | Metallic flakes under a clear coat; color= the paint | 3.0 m |
| `powder_coat` | Even matt coating with orange peel | 0.8 m |
| `chipped_paint` | Old paint flaking off rusty steel; color2= the older coat | 1.2 m |
| `enamel` | Glassy white enamel with black chips | 0.4 m |

## Stone

![stone](../../assets/materials/stone.jpg)

| Name | What it is | Size |
|---|---|---|
| `granite` | Speckled granite, rough | 0.8 m |
| `marble` | Polished white marble; color2= the veins | 1.0 m |
| `black_marble` | Polished black marble with white and gold veins | 1.0 m |
| `limestone` | Pale limestone with fossils and pores | 1.0 m |
| `sandstone` | Warm sandstone in beds | 1.5 m |
| `slate` | Split slate in thin flat layers | 0.8 m |
| `basalt` | Dark volcanic rock with gas holes | 1.5 m |
| `travertine` | Cream stone in bands, with long pits | 1.0 m |
| `terrazzo` | Polished chips in cement; color= the cement, color2= the chips | 1.0 m |
| `onyx` | Polished banded onyx; jade with a green color= | 0.3 m |
| `obsidian` | Black volcanic glass | 0.2 m |
| `lava` | Black crust over glowing cracks; color2= the glow | 4.0 m |
| `mossy_rock` | Rock with moss on top | 1.5 m |
| `cracked_stone` | Weathered stone with deep cracks | 1.5 m |
| `copper_ore` | Ore with native copper veins | 0.5 m |

## Ground

![ground](../../assets/materials/ground.jpg)

| Name | What it is | Size |
|---|---|---|
| `asphalt` | Road surface with stones in tar | 3.0 m |
| `gravel` | Loose rounded stones | 1.5 m |
| `sand` | Wind ripples in fine sand | 2.0 m |
| `soil` | Loose dark earth with crumbs | 1.5 m |
| `mud` | Wet mud with puddles | 2.0 m |
| `dry_earth` | Dried mud broken into plates | 2.0 m |
| `forest_floor` | Leaf litter over soil | 1.5 m |
| `snow` | Settled snow with sparkle | 2.0 m |
| `ice` | Frozen lake: white cracks in blue ice | 2.0 m |

## Building

![building](../../assets/materials/building.jpg)

| Name | What it is | Size |
|---|---|---|
| `concrete` | Cast concrete with bubbles | 2.0 m |
| `cast_concrete` | Fair-faced panels with joints and tie holes | 4.0 m |
| `brick` | Brick in mortar | 1.9 m |
| `brick_wall` | Bricks each of their own shade; color= the bricks, color2= the mortar | 2.5 m |
| `stone_wall` | Rubble wall in mortar | 3.0 m |
| `cobblestone` | Rounded paving stones | 1.5 m |
| `flagstone` | Large irregular slabs | 3.0 m |
| `plaster` | Smooth trowelled plaster | 2.5 m |
| `stucco` | Rough thrown render | 2.0 m |
| `old_plaster` | Plaster fallen off a brick wall; color2= the bricks | 3.0 m |
| `adobe` | Mud and straw wall | 3.0 m |
| `ceramic_tiles` | Glazed wall tiles; color2= the grout | 1.2 m |
| `checker_tiles` | Polished floor in two colours | 2.4 m |
| `roof_tiles` | Overlapping clay tiles | 3.0 m |
| `roof_shingles` | Overlapping slate or wood shingles | 3.0 m |

## Wood

![wood](../../assets/materials/wood.jpg)

| Name | What it is | Size |
|---|---|---|
| `oak` | Oiled oak | 1.2 m |
| `pine` | Pale pine with knots | 1.2 m |
| `birch` | Light even birch | 1.2 m |
| `walnut` | Dark walnut | 0.8 m |
| `mahogany` | Red mahogany | 1.0 m |
| `ebony` | Near-black ebony | 0.4 m |
| `varnished_wood` | Glossy lacquered wood of instruments and boats | 0.8 m |
| `weathered_wood` | Grey cracked barn wood, grain along z | 1.5 m |
| `painted_wood` | Paint peeling off boards; color= the paint, color2= the wood | 1.2 m |
| `charred_wood` | Burnt timber in black blocks | 0.8 m |
| `planks` | Boards side by side with nails | 2.4 m |
| `parquet` | Herringbone floor, varnished | 2.0 m |
| `plywood` | Sheet with glued layers at the edge | 1.0 m |
| `osb` | Pressed wood chips | 1.2 m |
| `bamboo` | Split bamboo with nodes | 1.0 m |
| `bark` | Deeply furrowed tree bark | 1.0 m |
| `cork` | Pressed cork | 0.3 m |

## Cloth

![cloth](../../assets/materials/cloth.jpg)

| Name | What it is | Size |
|---|---|---|
| `fabric` | Plain woven cloth | 0.2 m |
| `cotton` | Fine plain weave | 0.6 m |
| `linen` | Uneven natural threads | 0.6 m |
| `canvas` | Heavy tent and bag cloth | 1.0 m |
| `burlap` | Coarse jute sacking | 0.6 m |
| `denim` | Blue twill with white weft | 0.6 m |
| `wool` | Thick soft twill | 0.6 m |
| `felt` | Matted fibres | 0.4 m |
| `knit` | Knitted jersey stitches | 0.5 m |
| `silk` | Smooth, shiny along the threads | 0.6 m |
| `velvet` | Dark pile, light at the rim | 0.8 m |
| `nylon` | Ripstop of jackets and tents | 0.8 m |
| `carpet` | Looped pile | 2.0 m |
| `plaid` | Tartan of two colours; color2= the stripes | 0.8 m |
| `camouflage` | Four-colour woodland print; color= the ground | 1.0 m |
| `leather` | Grained leather, pebbles of 2 mm | 0.2 m |
| `suede` | Soft brushed leather | 0.5 m |

## Plastic and rubber

![plastic and rubber](../../assets/materials/plastic-and-rubber.jpg)

| Name | What it is | Size |
|---|---|---|
| `hard_plastic` | Semi-gloss moulded plastic | 0.4 m |
| `soft_plastic` | Matt soft-touch plastic | 0.3 m |
| `glossy_plastic` | Polished toy and appliance plastic | 0.3 m |
| `polymer_grip` | Stippled grip of tools and pistols | 0.25 m |
| `rubber` | Matt rubber | 0.4 m |
| `tire_rubber` | Tyre rubber, greyed and dusty | 0.7 m |
| `silicone` | Soft satin silicone | 0.2 m |
| `foam` | Open-cell foam | 0.5 m |
| `vinyl` | Embossed seat covers | 1.0 m |
| `epoxy` | Poured glossy floor | 3.0 m |
| `wax` | Candle wax | 0.2 m |
| `ceramic` | Glazed ceramic, bare clay at chips | 0.3 m |
| `carbon_fiber` | Twill carbon under resin | 0.6 m |

## Paper

![paper](../../assets/materials/paper.jpg)

| Name | What it is | Size |
|---|---|---|
| `paper` | Office paper | 0.36 m |
| `cardboard` | Brown box board with faint flutes | 0.6 m |
| `parchment` | Old stained parchment | 0.4 m |

## Glass and liquid

![glass and liquid](../../assets/materials/glass-and-liquid.jpg)

| Name | What it is | Size |
|---|---|---|
| `glass` | Clear glass | 0.3 m |
| `frosted_glass` | Etched glass | 0.5 m |
| `tinted_glass` | Coloured glass; color= the tint | 0.8 m |
| `water` | Clear water with small waves | 1.0 m |
| `gem` | Cut stone; color= ruby, emerald, sapphire | 0.03 m |
| `amber` | Fossil resin with bubbles; honey, too | 0.05 m |

## Organic

![organic](../../assets/materials/organic.jpg)

| Name | What it is | Size |
|---|---|---|
| `skin` | Human skin with pores and red areas | 0.4 m |
| `reptile_scales` | Overlapping scales; color2= the belly shade between them | 0.8 m |
| `alien_skin` | Wet hide with veins; color2= the veins | 0.8 m |
| `chitin` | Glossy insect armour with a colour shift | 0.3 m |
| `bone` | Old bone with fine cracks | 0.3 m |
| `horn` | Horn and claw in lengthwise layers | 0.4 m |
| `flesh` | Raw wet meat with fat | 0.4 m |
| `slime` | Translucent wet slime | 0.4 m |
| `leaf` | Leaf with veins; both sides show | 0.15 m |
| `moss` | Dense moss cushions | 0.4 m |
| `pearl` | Mother of pearl | 0.02 m |

## Sci-fi

![sci-fi](../../assets/materials/sci-fi.jpg)

| Name | What it is | Size |
|---|---|---|
| `sci_fi_panels` | Armour plates with seams and small hatches; color2= accents | 3.0 m |
| `heat_tiles` | Black shuttle heat-shield tiles | 2.0 m |
| `circuit_board` | Printed board with copper tracks | 0.15 m |
| `solar_cells` | Dark blue cells with silver lines | 1.7 m |
| `energy_core` | Glowing cells in a dark cage; color= the glow | 0.4 m |

## Effect

![effect](../../assets/materials/effect.jpg)

| Name | What it is | Size |
|---|---|---|
| `neon` | Lit tube; color= the light | 0.5 m |
| `screen` | Display with scan lines; color= the light | 0.5 m |
| `hologram` | See-through projected light | 0.5 m |
