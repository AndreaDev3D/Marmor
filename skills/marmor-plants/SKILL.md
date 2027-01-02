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
- **Tiny dots instead of sticks when a card is cut from the very end of a strip.** A stick in full height shows as a thin line beside the leaf. Two boxes of 1 mm in opposite corners hold the strip just as well: `box(0.001, 0.001, 0.001, at=(0.0005, H/2, 0))` and one at the other end and the lower edge. They vanish in the cut-out.
- **`uv_trim(along="level")`** keeps the strip running along x, also on a card that is higher than wide. Without it such a card turns the picture.
- **A long card must stay shorter than its strip.** The strip fills the height of the card, so a card lower than the strip shows more of its length: a card 1.80 x 0.092 on a strip 2 x 0.1 already passes the end, and the beginning appears again as a dark square at the tip. Take about 0.8 of the strip's length, or read the U values (0 to 1).
- **Let leaves end in a real point:** the width falls to nothing exactly where the card ends. A hair-thin tail of one or two pixels breaks into dashes.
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

### Trunk, branches and roots are one body

A plant that one walks up to grows from one field: trunk, roots, branches, rings and knots are `sdf_cones` in the same body, and only leaves and blades are cards.

- **One field for each kind of limb** (legs, toes, arms, cords), then `sdf_union(..., blend=)` between the fields. Inside one limb keep `blend` near 0.002: a large blend swells every joint of the chain and the limb looks like a string of beads.
- The join gets a wide blend (a third of the limb), so the bark flows from trunk to branch. Never let a finished branch stick through a finished trunk.
- Bark follows the limb: paint with the list the cones were built from, `near(LIST)` for the distance and `along(LIST)` for the length. The list of `sdf_cones` works as it is when its rows have nine numbers, the blend last. Rows of eight are read as `(x0,y0,z0, x1,y1,z1, r0,r1)`, not in the order of cones; mixed up, the distance is about 0 everywhere and the paint covers the whole plant. Plain rows count from 0 to 1 again in every segment, which shows as a ring at each joint. Give the rows ten numbers, `(x0,y0,z0, x1,y1,z1, r0,r1, way0,way1)` with the length so far as `way`, and the pattern runs on.
- `noise` and `mottle` give 0 to 1 with a middle of 0.5. Limits like `smoothstep(-0.3, 0, noise(...))` are always 1 and the wear never shows.
- **Long grooves up a trunk:** build each stem from three to five round cords that lie side by side and twist slowly about a common middle (radius 0.66 of the stem, half a radius off the middle). They melt to one limb with muscles and grooves that no noise gives. Roots and branches take fewer cords.
- **A lattice trunk:** place the knots of six-sided cells on a turned surface, run a bundle of cords from knot to knot, thinner in the middle than at its ends, and give the whole a blend of about half a bar. Long cells read as grown wood, square ones as a net.
- **Things held in a ring** (lenses, pods, eyes): a ring of 20 or more short cones, and the smooth body as a part of its own that sits a little inside the ring.
- **Sails, fans, webs between ribs:** model the sheet flat with `extrude2d` or a grid, cut holes and the torn rim out of the picture with `trim_sheet(cutout=true)`, and bend cards of 60 to 200 triangles with `uv_trim | set_position`. Two free edges follow the ribs, the third one hangs in an arc.
- **`solidify` on a leaf that is bent on the sheet can cross its own shell** and the bake stops. A leaf on a cut-out sheet needs no thickness: a plain `grid` with `set_position` is enough, the veins come from `paint(height=)`.
- **Hard scales on a limb:** many small `sdf_plates` that follow the surface, each tilted a little, with `sdf_offset` for round rims. One union with the limb, blend near the rim radius.
- **Nets, combs and grasses on a cut-out sheet:** a thread thinner than about 0.8 % of its piece of the sheet vanishes a few metres away. Teeth of a comb are two thirds as thick as their spacing. A net needs strong ribs (radius 0.006 on a piece 1 wide) and threads of 0.003 to 0.0045 between them. An ear of grass is forty fine hairs on a spindle, not two rows of arrows.
- **Threads of a net from a list of points:** leave out every point that lies closer than about three thread radii to the one before, otherwise `tube` stops with "too short for the miter joints", usually where the net narrows at its foot.
- **Pods, berries and bubbles that do not touch:** `sdf_cones([...]) | to_mesh(voxel=, detail=, threshold=0)`. Without `threshold=0` they melt into one lump. Keep them as a part of their own with `focus=["pods"], focus_tris=6` in `game_ready`; in one budget with a large plant they turn into polygons. Hundreds of them also go into `near_only=["pods"]`, or the far levels never get light.
- **Soft round fingers** (carpets, anemones): the round end of the cone is enough. Paint a light tip by the distance to a small field; a ball set into the tip gets an edge. About 100 triangles for each finger that is seen near.
- **Swollen bladders and fruits:** one cone with a steep change of radius leaves a crease. Follow the real profile with ten or more balls and a small blend. Let the veins fork: short cones along the skin from the stalk outwards, each thinner than the last. Lines drawn from noise look like a jigsaw.
- Leaf cards begin inside the limb and take the wind weight of the place where they sit.
- **Fiddleheads and coiled tips:** write the curve as a log spiral (radius falls by a fixed share for each turn) that runs smoothly into the stalk. Drop points that lie closer together than half the limb radius, or the coil fills up to a disc. Thickness falls with the radius of the coil.
- **Hollow jugs, cups and bowls:** make the outer body first, cut the hollow, and only then add rim and lid, or the cut eats them. Every cone ends in a round cap: let the last point of the outer body lie about 0.4 radius below the rim, or the cap stands above it as torn shreds. Wide thin bowls and caps are better from `sdf_plates`: a turned outline of 5 to 9 rings with 32 to 44 steps, a little wave at the rim, and `sdf_offset` for its thickness.
- **Hollow canes:** six to nine flat staves side by side on a circle with gaps, held by rings at the knots. It reads as a cane one can look through, and the gaps cost nothing.
- **Many small things on one body** (berries, drops, scars, glow spots): give them a field of their own and paint by it, `at(FIELD)` with `smoothstep(0.001, 0, ...)`. One mask colours all of them exactly at their edge, with any number of pieces.
- **Maze and brain patterns:** noise gives broad flat spots and torn walls. Take a gyroid, `abs(sin(X)*cos(Y) + sin(Y)*cos(Z) + sin(Z)*cos(X))`, with X, Y, Z = place times 30 plus a slow `mottle`. The walls keep an even width and distance and wind by themselves.
- **Sea fans, lungs, bare crowns:** fill the outline with points at an even distance, join neighbours (Delaunay), and take the cheapest way from every point to the root, with a cost of length to the power of 1.9 and a little chance. The ways share their first part, so the branches come by themselves and no spot stays empty. Radius = k*(1 + 0.55*tips^0.55). Arms above a limit become `sdf_cones` in the body, all others lie on ONE cut-out sheet with the same mapping, so the two meet.
- **A cut-out sheet of single pieces counts x from 0 to 1,** not from -0.5: a piece drawn round 0 comes back split in two halves beside its stem. `join` takes up to 1024 parts, so put a large net into joins of 600. `set_position` knows neither `fract` nor `<`: write `x - floor(x)` and `0.5 + 0.5*sign(x)`.
- **Cards along an arc:** write a cubic curve straight into `set_position` with the place on the sheet as its parameter. Six steps along it are enough for a frond; add `-k*abs(x)` across it for the fold at the midrib.
- **A family script:** ten plants that share frame, bark, preview and levels belong in one generator with one function for each kind. A kind returns only its field, its paint and its sheet; a new one takes 15 to 30 lines and all look like relatives.

## 3. Light on a Crown

Cards lit by their own normals look like a heap of boards. `normal_edit("radial", center=..., mix_factor=0.85)` gives a whole clump normals that point away from its middle.

- One centre for each head of leaves of a tree, behind and below the head. One centre 0.5 to 0.7 m under the ground for a patch of grass, clover or flowers.
- The engine's shader must not turn these normals round on the back of a card. Marmor's photo does, so half of a tuft looks dark in the picture and not in the game.

## 4. Levels and the Far Picture

- **All levels draw the same random numbers.** Draw them before the `continue` that leaves out a card, or the crown jumps when the level changes. Best is one generator per head or strand.
- From level to level: about half of the cards, each 1.15 to 1.5 times larger, tubes with 6, 4, 3 sides.
- Cards that lie flat (boughs of a needle tree) vanish when seen from the side. The middle levels need tilted ones.
- **`billboard(sides=3)`** is the last level of anything airy: three crossed pictures, 6 triangles. It holds the shade of the plant already. **Not for solid or twisted things** (thick trunks, cushions, screws, broad flat plates): there the crossing shows. End those with a mesh of 100 to 300 triangles.
- **Lattices and cages:** far levels close small openings by themselves (the report shows the genus `g=` falling). If a level is still far above its share, the bars are too thick for their gaps: fewer bars, larger gaps.
- **Carpets and clumps of closed pieces:** far levels give thin stems fewer sides and the same volume, and leave out the smallest pieces where hundreds are too many. Give `game_ready` levels such as `lods=[1, 0.25, 0.09]`: a plant that stands in thousands needs a light second level.
- **Curled stems and a rough trunk in one body:** the bark takes the triangles and the curls come out angular. Make a mask for the stems and write `attr("detail", expr="1 + 2.2*STEMS")` on the body before `game_ready`; keep the relief of the bark low. Look at the baked picture close up, the test shape does not show it.
- **Maze and furrow patterns on round bodies** (brain coral, moss cushions): a gyroid, `abs(sin(X)*cos(Y) + sin(Y)*cos(Z) + sin(Z)*cos(X))`, with the place pushed about by `mottle`. Use the place on the surface of the ball, not the raw x, y, z, so that the walls stand upright.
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
