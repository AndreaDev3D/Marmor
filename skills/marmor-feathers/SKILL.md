---
name: marmor-feathers
description: Feathers in Marmor for birds, griffins, angels, harpies and arrows - which feathers a wing has and in which order they lie, modelling single feathers barb by barb and photographing them onto one cut-out sheet, laying rows of feather cards along a wing with their own underside, body feathers as sculpted tiles, bones that open and fold a wing without gaps, levels of detail, triangles. Use when a model has wings with feathers, a feathered tail, crest, plume or coat, or when a wing looks like a comb, a leaf, a paper fan or one flat board, flickers where cards lie on each other, tears open when it folds, or shows the same feather over and over. Skin wings of bats, dragons and flying reptiles are in marmor-animals.
---

# Feathers

**A wing is a roof: long quills below, shorter and shorter rows of tiles over them, all pointing backwards and outwards.** What makes it believable is the order of the rows, one narrow and one wide side on each quill, and that it folds.

Method that games use: a few single feathers are modelled in full detail, photographed flat onto one picture with holes, and laid on the wing as bent cards that overlap ([Polycount](https://polycount.com/discussion/208366/how-to-uvmap-feathers-for-wings), [80.lv](https://80.lv/articles/how-to-create-hair-and-feathers-for-an-owl-harpy-character/)). Never one picture of a whole wing on one plane, when the wing is seen from near or folds.

## 1. The feathers of a wing

Seen from above, from the back edge to the front edge ([names](https://www.fws.gov/lab/featheratlas/glossary.html), [flight feathers](https://en.wikipedia.org/wiki/Flight_feather)):

| Row | Hangs on | Number | Shape |
|---|---|---|---|
| Primaries | hand | 9 to 11 | longest, pointed, front vane a third as wide as the rear one; the tips stand apart like fingers |
| Secondaries | forearm | 9 to 14, more on long wings | shorter, broad, round end; together one smooth edge |
| Tertials | elbow to body | 3 to 5 | close the gap to the body |
| Greater coverts | over the quills of these | one for each quill | about 40 to 50 % as long |
| Median, lesser coverts | front half of the arm | 1 to 3 rows | shorter in each row, like roof tiles |
| Thumb feathers (alula) | wrist | 3 or 4 | small, on the front edge |
| Front edge | | many | tiny scales: sculpt and bake them, no cards |

- **The narrow vane always looks to the front edge and to the tip of the wing.**
- From above each feather lies over the next one further out; from below it is the other way round.
- The underside has rows of its own, paler and duller. Give it its own picture.
- The arm has flesh. Rows start on a real arm with a thick front edge, and thin out to the back.
- The tail is a fan of 10 to 12 feathers; the middle pair lies on top.

## 2. One feather

`feather(length, (front, rear), ...)` lies flat from x = 0 along x, front vane at +y, barb by barb, with a shaft, loose down at the quill and places where the vane came apart.

| | front : rear | `tip` | `down` | `splits` |
|---|---|---|---|---|
| Primary | 1 : 2.2 to 3 | 0.2 to 0.35 | 0.08 | 2 to 4 |
| Secondary | 1 : 1.5 | 0.8 | 0.12 | 2 or 3 |
| Covert | 1 : 1.15 | 0.9 | 0.25 | 1 |
| Body feather | 1 : 1 | 1 | 0.5 | 1 |
| Plume | 1 : 1, very narrow | 0.1 | 0 | 0, `bend` 0.1 to 0.2 |

- **5 to 7 different ones are enough** (two primaries, three secondaries, four to six coverts), taken in turn. One alone is seen as a pattern at once.
- Colour runs along the feather: pale and downy at the quill, full colour in the middle, tip in its own colour. Shaft lighter or darker than the vane. Fine streaks along the barbs. Paint by `expr` with x as the way along the feather.
- Damage belongs to the feather (`splits`), not to the outline of the wing.

## 3. The sheet

Pieces of one height side by side in one strip, `join`ed. **With `cutout=true` a part shorter than the sheet holds single pieces, and x = 0 is the left edge of the picture.** Leave 1 % of air between pieces.

```marmor
def dye(p, l, base, tip) = p | mat("plume", color=base, roughness=0.62) | paint(tip, expr="smoothstep(0.55*l, 0.95*l, x)")
  | paint("#CDBDA6", expr="0.8*smoothstep(0.22*l, 0.1*l, x)") | paint("#8D7A66", faces="shaft")
_long = join([feather(0.31, (0.015,0.034), tip=0.25, seed=1) | dye(0.31, "#4F8288", "#5B4354") | move(0.004,0,0), feather(0.31, (0.015,0.034), tip=0.3, seed=2) | dye(0.31, "#A3988C", "#6A5560") | move(0.324,0,0)])
_short = join([feather(0.095, (0.018,0.021), tip=0.9, down=0.25, splits=1, seed=3+i) | dye(0.095, "#5C9490", "#8FB08C") | move(0.004+0.106*i,0,0) for i in range(6)])
trim_sheet("plumes", ["_long", "_short"], size=0.64, resolution=1024, cutout=true)
U = 1/0.64
quills = feather_row([(0.02,0.07,0, 0,1,0, 0.18,0.056), (0.30,0.04,0, 0.35,1,0, 0.23,0.052), (0.42,0,0, 1,0.5,0, 0.31,0.05), (0.46,-0.01,0, 1,0.05,0, 0.29,0.046)], 20,
  sheet="plumes", strip=("_long", 0.004*U, 0.314*U), under=("_long", 0.324*U, 0.634*U), bones=["fore","hand"], stack=0.001, roll=-6)
coverts = feather_row([(0.02,0.05,0.006, 0,1,0, 0.09,0.042), (0.32,0.01,0.006, 0.4,1,0, 0.12,0.042), (0.46,-0.02,0.006, 1,0.2,0, 0.12,0.036)], 22,
  sheet="plumes", strip=[("_short", (0.004+0.106*i)*U, (0.099+0.106*i)*U) for i in range(6)], bones=["fore","hand"], stack=0.0003, roll=-8)
```

## 4. Rows on the wing

`feather_row(KEYS, count, ...)`: a key is `(root x,y,z, direction x,y,z, length, width)`. Four or five keys describe a whole row; between them everything runs smoothly. **Write the keys from the body to the tip of the wing,** then every front vane looks the right way.

- **Width of a card is 1.6 to 2 times the distance to its neighbour,** or one sees through the wing. The distance at the tips counts, not at the roots.
- `stack` lifts each feather over the one before it, and `roll` tilts it like a tile. Without both, cards lie in one plane and flicker. 0.4 to 1 mm for quills, 0.2 mm for coverts, and 6 to 8 degrees of roll.
- Rows lie on each other: about 5 mm from quills to greater coverts, 4 mm to the next.
- `cup` 0.08 to 0.12 and `droop` 0.03 to 0.06: a flat card is seen as a card. Two columns and five rows of quads for quills, one column less for far levels.
- `under=` adds a second card seen from below, with its own picture. It doubles the triangles of the row; coverts need it only where one sees below them. Look at the underside with the wing turned over: from below, with the light above, every wing is black.

## 5. The body

Body feathers are tiles in the skin, not cards: sculpt or compute them like fur (see `marmor-animals`), but short, broad and with a shaft line, 2 to 3 times as long as wide, tiny on the face, larger on the breast. Then a few dozen real cards where the outline needs them: nape, breast, shoulders, thighs, and a dense band over the root of the wing and of the tail, so that no row begins on bare skin.

**Tiles by formula.** `u` runs along the body, `v` round it (a whole number of tiles, or the seam shows): `"a = v - round(v); b = v - 0.5 - round(v - 0.5); s = u/2 - floor(u/2); t = u/2 + 0.5 - floor(u/2 + 0.5); max(s*(s < 1 - 2*a*a), t*(t < 1 - 2*b*b))"` is 0 at the root and 1 at the tip of the feather on top: use it as height, darken the roots, lighten the tips, and put fine strands along the body over it. The axis must never leave the body where it is seen: at that point all tiles meet in a star. Give neck and breast an upright axis and the trunk its own, blended across the shoulder.

## 6. Bones that fold the wing

Folded, **the primaries slide under the secondaries like a closing fan**. One bone for the whole hand cannot do that ([group based rigging of feathered wings](https://tdl-ir.tdl.org/handle/1969.1/ETD-TAMU-2011-12-10635), [folding a bird wing](https://blenderartists.org/t/folding-the-wings-of-a-rigify-standard-bird-rig/1516177.md)):

- upper arm, forearm, hand;
- on the hand 3 feather bones (first, middle, last primary), on the forearm 2 (outer, inner secondary), 1 for the tertials;
- every feather is stiff and hangs between its two neighbouring feather bones: `bones=[...]` of `feather_row` writes these weights.

Folding: elbow and wrist close to 25 to 35 degrees, and the feather bones turn against it until all quills point backwards along the body. Check it at open, a third, two thirds and shut, from above **and** below.

All turns are about the axis that stands on the wing. Work them out from directions, not by eye: turn of a bone = (direction shut - direction open) - (the same for its parent). The trial wing (upper arm 18 cm, forearm 21, hand 11) took upper arm 43, forearm -75, hand 97, first to last primary -47, -19, 16, inner and outer secondary 34, 48, tertials -43 degrees.

- **Coverts on the hand hang on the feather bones as well** (`prim_a` ... `prim_c`). Left on the hand bone they stick out in front of the wrist when the wing is shut.
- Primaries lie 4 mm lower than secondaries at the root, or they cut through them on the way in.
- Give all turns in one `pose([...], contact=true)`.

### Or: a second, folded wing

A fold with bones needs about ten bones a wing and still shows clutter at the shoulder. For an animal seen at rest on the ground **and** in the air, two wings that swap are simpler and look better in both states:

1. **Shell:** the trunk made 10 to 15 % thicker, hollowed, cut to the outline of the folded wing as seen from the side (`sdf_cut`, `sdf_offset`, `sdf_intersect` with a plate). It gives the shoulder its round edge.
2. **Feathers on it,** from the lowest row up: primaries, secondaries, greater, median and lesser coverts, one more short row at the front edge. Each key is root and tip on the reference image seen from the side; the third coordinate comes from the shell.
3. **`up=[...]`, one direction for each key:** the way the shell faces there. With one direction for the whole row the upper feathers cut into the flank.
4. **`droop`** follows the curve of the body: how far the tip lies below the line that touches the shell at the root, divided by the length. 0.13 to 0.2 on a round trunk.
5. One bone `fold_L` / `fold_R` holds shell and feathers. On the ground the open wing shrinks into the shoulder (scale 0.03), in the air the folded one does. Swap during the first beat.

## 7. Levels

| Level | What stays |
|---|---|
| Near | all rows, 5 x 2 quads for quills |
| Middle | quills 3 x 1, no underside cards for coverts |
| Far | one card for 3 or 4 quills, coverts only in the skin |

**Getting them through `game_ready`:** name the cards in a group, `groups=[("feathers", ["wings", "covers", "tail"])]`. They become one see-through mesh with levels of its own on the same skeleton, and the body stays opaque. This also works for a few loose feathers (a bundle as an item): a named group makes them one mesh with levels, however few they are. All cards of one part must have the same material: rows with `under=` are one-sided, rows without are double-sided, so keep them in separate parts. A pose for a test picture must then be given to both meshes. Check after the export that no feather hangs on a bone of the other side: mirrored wings in one list are the usual cause.

## Looks wrong

| Seen | Cause | Do |
|---|---|---|
| A comb | Gaps between quills | Wider cards or more of them |
| One board | All in one plane, equal colour | `roll`, `cup`, tint every second one a little |
| A paper fan | All of one length and shape | Lengths from the keys, primaries pointed and secondaries round |
| Flicker | Cards at one height | `stack`, `roll` |
| Feathers bend like rubber | Smooth weights along the feather | One weight for the whole feather: `bones=` |
| Hole at the body or wrist | No tertials, no coverts over the joint | A row more; coverts hang on the arm, not on the feather bones |
| Checkerboard | Feathers of a row too different in colour | Neighbours differ by a tenth, not by a tone |
| Leaves | Vanes equal, shaft too thick, tip too pointed | Front vane narrow, shaft 1.5 to 2 % of the length |
