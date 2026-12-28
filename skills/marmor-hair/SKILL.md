---
name: marmor-hair
description: Hair, eyebrows, eyelashes, beards and manes as hair cards in Marmor - planning a cut from a picture (whorl, parting, hair line, big locks), drawing the strand picture with a clean cut-out, laying and bending cards, layers from the scalp up to loose strands, smooth normals that hide the cards, brows and lashes that follow face keys, cards that cross, hair under a helmet, triangles and draw calls, settings in engines. Use when a character, creature or doll needs hair, fur tufts, brows, lashes or a beard, when hair looks like leaves, feathers, a helmet, noodles or flat paper, when black gaps, white rims or a bald spot show, or when a full blink tears the lashes.
---

# Hair: Cards That Read as Hair

Game hair is a few hundred bent strips, each with a picture of many strands on it. One card is never a hair and never a whole lock: **a lock is 1 to 4 narrow cards of different length over a loose, wider one.** That single rule makes the difference between hair and leaves.

Work in this order: plan the cut, draw the strand picture, cover the scalp, lay the big locks by hand, fill, loose strands last. Look at it from 1.5 m and from 40 cm after every layer.

## 1. Plan the Cut

Take the picture and mark, on it, before any card:

- **The whorl** (crown). All hair combs away from it. Off the middle on almost everybody.
- **The parting, the hair line** (forehead, temple, sideburn, behind the ear, nape) **and the flow** between them, as arrows.
- **The big locks.** Count them: a short man's cut has 20 to 30. These you lay by hand, one by one. Only the filler is scattered.
- **Two shapes:** the scalp, and a smooth hull at the outer outline of the hair. The height of a card is a share of the way between them, so the outline of the picture is met.

A cap of hair painted on the scalp in the root colour goes under everything, about 0.5 cm beyond the cards, with a soft broken edge. It closes the gaps and softens the hair line.

## 2. The Strand Picture

One strip, drawn with numpy and Pillow. For a head put 8 to 20 such strips side by side in one 2048 picture and draw it at double size first.

```python
import numpy as np; from PIL import Image
R = np.random.default_rng(1); W, H = 256, 1024; rows = np.arange(H); t = rows / H
root, tip = np.array([45, 38, 34.]), np.array([120, 105, 92.])
grey = lambda k: (root + (tip - root) * np.clip(t / 0.8, 0, 1)[:, None]) * k
C = np.repeat(grey(0.8)[:, None], W, 1); A = np.zeros((H, W))              # the ground has hair colour too: no white rim at the cut
for i in range(300):
    mid, stop = [(0.24, 0.88), (0.52, 1.0), (0.78, 0.93)][R.integers(3)]    # three bundles of different length: uneven points, not a leaf
    x0, end, start = mid + R.normal(0, 0.10), stop * R.uniform(0.9, 1), 0.22 * R.random() ** 1.4       # scattered roots: no hard upper edge
    x = (x0 + (mid - x0) * 0.75 * t ** 1.3 + (0.5 - mid) * 0.5 * t ** 1.6 + 0.012 * np.sin(5 * t + R.uniform(0, 6))) * W
    half = 2.2 * np.clip((end - t) / 0.45, 0, 1) ** 0.7 * np.clip((t - start) / 0.1, 0, 1)
    col = grey((0.65 + 0.5 * i / 300) * R.uniform(0.92, 1.08) * (1 + 0.3 * np.exp(-((x0 - 0.42) / 0.12) ** 2)))    # low strands dark, high ones light, one soft streak
    for o in range(-3, 4):
        px = np.floor(x).astype(int) + o; k = np.clip(half + 0.5 - abs(px + 0.5 - x), 0, 1) * ((t > start) & (t < end) & (px >= 0) & (px < W)); px = px.clip(0, W - 1)
        C[rows, px] += (col * (1.05 - 0.05 * o * o) - C[rows, px]) * k[:, None]; A[rows, px] += (1 - A[rows, px]) * k
Image.fromarray(np.dstack([C, A * 255]).clip(0, 255).astype(np.uint8), "RGBA").save("strip.png")
```

| Strip | How many | For |
|---|---|---|
| dense, closed | 3 | the base on the scalp |
| cropped, short | 2 | sides and nape |
| medium | 3 | the middle layer |
| locks with three uneven points | 2 | the locks one sees |
| wisps | 3 | edges |
| single hairs | 2 | the outline |
| brows, lashes | 4 + 3 | section 5 |

- **130 to 330 strands in a long strip.** Low ones dark, high ones light. Neighbours differ by about 8 %; with 20 % it looks like wood.
- **All strips have the same mean brightness** (within 6 %), or the cards show as tiles.
- **Roots start scattered** over the first fifth of the strip. A hard upper end looks stamped.
- **Hair colour also under the transparent part.** Otherwise a white rim shows.
- One or two soft lighter streaks along the strands replace the shine that a flat card does not have.

## 3. Cards on a Head

A card is drawn flat first, at its place in the picture; `uv_project` gives it exact UVs; then `set_position` bends it onto the head. Three locks, four parts, one macro for the path:

```marmor
# Locks on a scalp of radius 1. A card is drawn flat first, at its place in the picture, and then bent onto the head
turns = [-44, -2, 40]; arcs = [62, 52, 66]                       # degrees: where a lock starts round the crown, how far it falls
def path(l, u, s, lift, side, half, share) = curl(turns[l] + side + 26*s*s, 64 - arcs[l]*share*s, 0.97 + (0.1 + lift)*sin(pi*min(1, 0.2 + 0.75*s)) + 0.05*s + half*(0.12 - u*u), u*half*2*min(0.5 + 1.25*s, 1.17 - 0.42*s, 1))
def curl(a, b, r, side) = (r*sin(rad(a))*cos(rad(b)) + side*cos(rad(a)), -r*cos(rad(a))*cos(rad(b)) + side*sin(rad(a)), r*sin(rad(b)))
_flat = polyhedron([(l + 0.02 + 0.48*j, 0.995 - 0.99*i/8, 0) for l in range(3) for i in range(9) for j in range(3)],
    [[27*l + 3*i + j, 27*l + 3*i + 3 + j, 27*l + 3*i + 4 + j, 27*l + 3*i + 1 + j] for l in range(3) for i in range(8) for j in range(2)])
  | uv_project("view", view="top", orthographic=true)
_hull = sphere(1.15, segs=32) | smooth()
def finish(p) = p | smooth() | data_transfer(_hull, data=["normals"], loop_mapping="polyinterp_nearest", mix_factor=0.9)
  | mat("hair", color="#5B4E46", roughness=0.5, double_sided=true)
scalp = sphere(1, segs=48) | smooth() | mat("scalp", color="#3A2F29", roughness=0.8)
# lift, turn to the side, half width, share of the length: one loose card below, three narrow strands above
hair_0 = _flat | set_position("path(floor(x), x - floor(x) - 0.5, 1 - y, 0, 0, 0.24, 0.88)") | finish()
hair_1 = _flat | set_position("path(floor(x), x - floor(x) - 0.5, 1 - y, 0.1, 0, 0.11, 1)") | finish()
hair_2 = _flat | set_position("path(floor(x), x - floor(x) - 0.5, 1 - y, 0.07, 11, 0.1, 0.84)") | finish()
hair_3 = _flat | set_position("path(floor(x), x - floor(x) - 0.5, 1 - y, 0.05, -12, 0.1, 0.93)") | finish()
```

For the picture, take `color_map="strip.png", alpha_mode="mask", alpha_cutoff=0.35` in place of `color` (paths start at the script's folder).

- **`_hull` gives the normals.** Cards that keep their own normals sparkle and show every edge. Mix 0.9 for all that lies on the head, 0.3 for cards turned round: at 0.6 those turn black.
- **5 to 10 rows per card**, closer where the path bends. Two quads across with a slightly raised middle for wide and free cards, one for the rest.
- **6 to 10 times as long as wide.** To shorten a card cut the root end of the picture, never the tip.
- **A free lock needs an underside:** a card turned round 0.17 cm below it, or it is black from below. No cards on edge to give it a side: whoever stands on their back sees them black. We tried, and took them all out again.

### Layers of a short cut

750 cards, 10,954 triangles, sizes in cm:

| Layer | Cards | Half width | Length |
|---|---|---|---|
| 1. Base on the scalp | 229 | 1.0 to 1.25 | 3 to 5.4 |
| 2. Whorl: two flat spirals, the middle closed with short cards | 28 | | short |
| 3. Sideburns, nape, temple: thin strokes over the line | 125 | 0.18 to 0.4 | 1 to 1.8 |
| 4. Middle strips | 88 | 0.75 to 1.05 | 3.4 to 6.8 |
| 5. Combed locks on top, then the big ones by hand | 250 | 0.6 to 1.8 per lock | 4.6 to 7.6 |
| 6. Wisps and single hairs at the outline | 30 | thin | |

After layer 1, test a few thousand points of the scalp and add a card wherever skin shows (31 here).

## 4. Cards That Cross

Sheets that cross inside one part are refused in strict mode, and in a picture they show a hard line. Different parts may cross.

Test every pair of cards (does an edge of one go through a triangle of the other, with 0.02 cm to spare?), then colour the graph: the card with the most coloured neighbours chooses first, each colour becomes a part. 750 cards gave 14 parts. Do not heap filler on one spot; that once gave 53.

## 5. Brows, Lashes, Beard

- **Brows** are not a strip. Per side 5 rows of 17 small cards, half width 0.21 cm at the nose and half of that outside, 0.6 to 1 cm long. **The hair turns along the brow:** almost upright at the nose (82 degrees), flat and slightly down outside (-34).
- **Upper lashes:** 13 cards per eye, 0.5 to 0.7 cm, curling up. **Lower:** 8 cards, 0.27 cm. Build both from the line of the lid, so they follow when the lid is edited.
- **Upper and lower lashes are two parts.** In one part a full blink is refused, because it passes through itself.
- **Paint the brow first, then lay the cards.** Three strokes along the brow (radius 0.27 cm, `falloff=0.6`, `snap=true`) in the colour of the hair at 90 % opacity; at 72 % every gap still looks like skin. About 100 cards per side then only break up the edge: a main field, a flat row along the lower edge, ten short upright ones at the inner end.
- **Hang the hairs on the finished skin, not on the cage.** A sculpted frown muscle stood 0.23 cm in front of the cage and swallowed 122 of 1,616 hair points: the brow had holes. Measure the height on the exported skin and stay 0.06 cm in front of it. To tell a buried hair from a missing one, draw the brows once without the skin.
- **Brows and lashes need the keys of the skin:** the same names, each point moved as the skin below it (`marmor-faces`). Check brow up, brow down and blink.
- **Stubble** is paint on the skin, cooler and darker, no cards. A beard is built as in section 3, from the chin outwards.

## 6. Helmets, Bones, Engines

- **Under a helmet** measure `clearance` between hair and lining. Hair that does not fit needs a second, flat version or a switch that hides it with the helmet on. Keep brows and lashes in another mesh than the hair, or they vanish with it.
- **Short hair is rigid on the head bone.** A fringe or ponytail longer than about 8 cm wants 2 or 3 bones of its own.
- **Mask, not blend.** `alpha_mode="mask"` sorts correctly and casts shadows; blended cards show the back ones in front.
- **Unity, URP Lit:** *Alpha Clipping* on with *Threshold* 0.35, *Render Face* Both. In the import of the picture switch on *Preserve Coverage* and give it the same *Alpha Cutoff*, or the hair gets thin at a distance.
- **Lower levels** drop whole cards, the smallest first, and widen the neighbours. Reducing the triangles of single cards tears them.
- **Budget:** 8,000 to 15,000 triangles for the hair of a hero, about as much as the head itself; 1,500 to 3,000 for a side figure.

## 7. When It Does Not Look Right

| One sees | Cause | Cure |
|---|---|---|
| Leaves, feathers | One wide card per lock, one point | Narrow cards of different length, uneven points in the picture |
| Black locks from the side | Undersides | A card turned round, normals mixed 0.3 |
| Horns, a claw at the crown | Tufts lifted from the root | Flat over the whorl, lift only the end |
| Stamped squares | Hard roots, uneven brightness | Scattered roots, equal means |
| Noodles, kinks | Rows evenly spaced | More rows where it bends |
| Saw teeth at the nape | Wide cards end on the line | Stop them 0.35 cm inside, thin strokes over the line |
| Black fuzz on the skyline | Locks that point at the viewer | No lifted tips in front of the crown |
| Black, blunt tufts on the crown, from the front | At eye height one looks under every card that lies flat or rises over the crown; a turned card below is in the shade too | Make each crown card an arch, more bent than the head: root low, highest in the middle, tip 0.2 to 0.35 cm down again. Layers close together (base at 0.75, middle at 0.9 of the hair's height), roll below 7 degrees, nothing on edge. Then a few thin cards over the crest |
| Lines round the cards | The studio view draws outlines on open sheets | Judge in `iso+photo=24` |
| White rim | White under the transparent part | Hair colour everywhere |

## Sources

Order of work, densest cards first and loose strands last: [Techniques for game character hair, 80.lv](https://80.lv/articles/techniques-for-game-character-hair-creation) (its example has about 40,000 triangles, "quite heavy for hair"). Unity: [texture import](https://docs.unity.com/en-us/engine/6000.0/manual/materials-and-shaders/textures/textures-reference/texture-type-default), [URP Lit](https://docs.unity.com/en-us/engine/6000.0/manual/materials-and-shaders/built-in/shaders-in-universalrp/reference/lit-shader). All other numbers were measured on one short cut built in Marmor. Long hair, bones in a ponytail and the budgets are rules of thumb, not tested here.
