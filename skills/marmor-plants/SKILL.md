---
name: marmor-plants
description: Trees, bushes, flowers, grass, ferns, moss, vines, corals and mushrooms for games in Marmor, as families that share one texture sheet, with levels of detail, a far picture and wind weights. Use when the user asks for a plant, tree, bush, flower, grass, reed, fern, moss, vine, ivy, coral, kelp, mushroom, foliage, vegetation, ground cover or a biome full of them, or when leaves look like loose confetti, are dark on one side, show the wrong colour at their edges or cost too many triangles.
---

# Plants in Marmor

A plant is seen a hundred times at once, mostly from far. So: one texture sheet for a whole family, few triangles, a cheap last level, and leaves that are lit as a crown and not as boards. A trunk that one walks up to and touches is sculpted instead (`marmor-organic`).

## 1. One Sheet for a Family

Model twigs, tufts, petals and bark once, flat, at real size, and bake them with `trim_sheet(..., cutout=true)`. Every plant of the land then wears cards and tubes cut from that sheet: one material, one draw call per plant.

```marmor
def R(a, b, s) = a + (b - a)*random(s)
def leaf(x, y, a, L, W, z) = sheet([[(-0.0012, 0, 0), (0, 0, 0.001), (0.0012, 0, 0)], [(-W*0.5, L*0.45, 0.004), (0, L*0.45, 0), (W*0.5, L*0.45, 0.004)], [(-0.0008, L, 0), (0, L, 0.001), (0.0008, L, 0)]], t=0.0015) | rot(0, 0, -a*57.29578) | move(x, y, z)
def twig(k, i) = join([leaf(-0.75+0.5*k, -0.18+0.045*i, (1-2*(i % 2))*R(0.6, 1.1, i+9*k), R(0.09, 0.13, i+7*k), 0.05, 0.003+0.002*(i % 5)), tube([(-0.75+0.5*k, -0.21, 0), (-0.75+0.5*k, 0.17, 0.003)], r=[0.006, 0.002])])
def edge(H) = [box(0.004, H, 0.004, at=(-1.06, 0, 0)), box(0.004, H, 0.004, at=(1.06, 0, 0))] | move(0, 0, 0)
_twigs = join([join([join([twig(k, i) for i in range(8)]) for k in range(4)]), edge(0.42)]) | mat("leaf", "#3F7D3E", 0, 0.45) | paint("#9CC25A", expr="0.8*smoothstep(0.42, 0.7, mottle(x*8, y*8, z*70, 3))")
_bark = box(2.3, 0.30, 0.03) | mat("bark", "#6E5548", 0, 0.95) | paint("#33241E", height=-0.01, expr="u = y*20 + 1.8*noise(x*2.2, y*3, 0); a = u - floor(u); smoothstep(0.26, 0.05, min(a, 1-a))")
trim_sheet("wood", ["_twigs", "_bark"], size=2, resolution=512, cutout=true)
def card(W, H, U, nx, ny) = grid(W, H, nx=nx, ny=ny) | uv_trim("wood", "twigs", along="level", offset=W/2+U) | set_position("(x, -0.6*x*x, y + H/2)")
def spray(i, n) = card(0.5, 0.42, 0.5*(i % 4), 2, 2) | rot(0, 0, 73*i) | rot(0, 18+62*i/n, 0) | rot(0, 0, 137.5*i) | move(0, 0, 0.5)
_stem = grid(0.5, 0.30, nx=4, ny=6) | uv_trim("wood", "bark", along="level", offset=0.25) | attr("T", expr="x/0.5+0.5") | attr("Q", expr="6.28*(y/0.30+0.5)") | set_position("((0.03-0.012*T)*cos(Q), (0.03-0.012*T)*sin(Q), 0.62*T-0.05)") | flip_faces() | merge(0.0004) | smooth()
_crown = join([spray(i, 14) for i in range(14)]) | normal_edit("radial", center=(0, 0, 0.35), mix_factor=0.85)
bush = join([_crown, _stem]) | vcolor("wind", expr="(1, 1, 1, min(1, max(0, z)/1.0))")
bush_far = bush | billboard(sides=3, resolution=512, name="bush_far") | move(2, 0, 0)
```

- **The sum of the strip heights, plus 0.1 m for each strip, has to fit into `size`.** Each strip is longer than `size`; two thin sticks at its ends (`edge`) hold the strip's height, so that it does not depend on where the leaves happen to lie.
- **`uv_trim(along="level")`** keeps the strip running along x, also on a card that is higher than wide. Without it such a card turns the picture.
- **Two colours in one strip:** paint by `x>0`. Half of the family wears the left half, half the right. That is how one sheet gives a green and a violet land.
- **Every cell keeps its leaves inside.** A twig that reaches over the edge of its cell shows up as half a leaf of the neighbour's colour on the next plant. Take the reach of the longest twig (`length * sin(angle)` plus half a leaf) and keep it under half of the cell.
- **`rot()` takes degrees, `sin()` in a formula takes radians.** A leaf function that hands an angle in radians to `rot` hardly turns its leaves: star flowers show one petal, tufts one blade. From far it looks like a thin plant, not like a bug. Look at the finished sheet once at full size.
- Paint with `mottle(x, y, z*70, seed)`: with the height of each leaf in the formula every leaf gets its own colour.

## 2. Cards, Tubes, Cups

| Piece | How | For |
|---|---|---|
| Stand | A card on its foot, cupped a little (`-0.6*x*x`) | twigs, tufts, grass |
| Blade | A strip along a curve, its width at right angles to it | fern fronds, vines, palm leaves, kelp |
| Limb | A card rolled round a curve | stems, trunks, roots |
| Cup | A card rolled round the upright axis, radius and height by formula | blossoms, funnels, sponges, mushroom caps |

- **A card rolled up with T along x and the angle along y looks inwards.** Add `flip_faces()` before `smooth()`. A preview that draws both sides hides this, an engine that culls back faces shows a hollow trunk. Check it once per piece: the normal has to point away from the middle line. Ends that are broken open have an inner wall on purpose.
- **Thick trunks:** two to six cards side by side round the trunk, or the bark is stretched. `join` them, then `merge(0.002) | smooth()`, or a crease shows between the panels. Bark whose formula uses `sin` and `cos` of the angle round the trunk has no colour step at the seam either.
- Let every limb begin inside the one before it (0.3 to 0.6 of its radius).
- Hanging strands of several pieces: start each piece about a tenth earlier than the last one ended, or the leaves leave a gap at the bend.
- `join([...])`, not `add`: cards are open sheets and a boolean cannot melt them.

## 3. Light on a Crown

Cards lit by their own normals look like a heap of boards. `normal_edit("radial", center=..., mix_factor=0.85)` gives a whole clump normals that point away from its middle.

- One centre for each head of leaves of a tree, behind and below the head. One centre 0.5 to 0.7 m under the ground for a patch of grass, clover or flowers.
- The engine's shader must not turn these normals round on the back of a card. Marmor's photo does, so half of a tuft looks dark in the picture and not in the game.

## 4. Levels and the Far Picture

- **All levels draw the same random numbers.** Draw them before the `continue` that leaves out a card, or the crown jumps when the level changes. Best is one generator per head or strand.
- From level to level: about half of the cards, each 1.15 to 1.5 times larger, tubes with 6, 4, 3 sides.
- Cards that lie flat (boughs of a needle tree) vanish when seen from the side. The middle levels need tilted ones.
- **`billboard(sides=3)`** is the last level of anything airy: three crossed pictures, 6 triangles. It holds the shade of the plant already. **Not for solid or twisted things** (thick trunks, cushions, screws, broad flat plates): there the crossing shows. End those with a mesh of 100 to 300 triangles.
- **Every level keeps the stems.** A far level that drops trunk, arms or hanging threads leaves a crown that floats. Give counts a floor (`max(min(n, 3), n*share)`) and make the far picture or cards 5 to 18 % taller: thin tips are lost first, and the plant shrinks at the change.
- `vcolor("wind", ...)`: alpha = how far a place moves, 0 at the foot, 1 at the tips. Hanging plants count downwards from the roof, vines on a wall from the wall.

## 5. What Makes a Family Believable

- Different silhouettes before different colours: a flame, an umbrella, a bottle, a screw. Seen black against the sky each tree of a land should have a name.
- 137.5° from one leaf or strand to the next, never even steps. Lengths of 0.8 to 1.15.
- Sizes around the player: something under the ankle, at the knee, at the head, far above. Without the smallest ones the ground looks swept.
- Fringe on moss: a cushion with short sprigs along its upper half reads as moss, a bare one as a stone.
- Glow (`emissive` in the paint) in dots, rims and cracks, not on whole leaves. It does not light the ground, say so in the notes.
- **Bark plates, scales, collars overlap:** each plate 1.3 to 1.4 times as wide as its share of the ring, every second one a little further out and lower, the next row turned by half a plate. Narrow plates read as fringe, plates on one radius melt into a tube. One torn tip per plate, not five.
- **Roots leave the trunk under a cuff.** A tube that starts on the bark looks plugged in. Let it start inside, and lay a short flared collar over the joint.
- A colour variant is a second BaseColor picture: turn only one range of hues, keep light, normals and glow. No second model.
- Strips on the sheet that wrap round a tube must close: use `cos(k*y), sin(k*y)` in the noise, with `k = 2*pi/height of the strip`; the same along a strip that repeats.
- Notes for the engine: pivot (ground, wall or roof), cut-out 0.4 with coverage kept in the mip maps, both sides, collision only for what stops a player.

## 6. When It Does Not Look Right

| You see | Cause |
|---|---|
| Thin tufts, flowers with one petal | angle in radians given to `rot()` |
| Hollow trunk in the engine, fine in Marmor | rolled card without `flip_faces()` |
| Flakes of another colour in the crown | twigs reach over the edge of their cell |
| A crease or colour step up the trunk | panels not merged; bark not seamless round |
| A crown of boards | no `normal_edit` |
| The plant changes its shape at a distance | levels draw different random numbers |
| A cross in the middle of a far trunk | `billboard` on something solid |
| Crown floats at a distance | the far level left out the stems |
| Bark looks like fringe or like a pipe | plates too narrow, or all on one radius |
| `set_position` "folded flat" on a short wide tube | divisions along and round are swapped, or it bends tighter than its radius |
| Twigs under the ground | twigs of the lowest ends point down: give their direction a smallest height |
| Every plant takes long although the sheet is kept | the parts of the sheet are too fine: small balls on a sheet need 8 sides |
