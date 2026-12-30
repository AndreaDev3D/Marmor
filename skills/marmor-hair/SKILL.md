---
name: marmor-hair
description: Hair on a head in Marmor as hair cards - choosing between a sculpted mass, cards or both, planning a cut from a picture (big locks, whorl, hair line, flow), drawing strand pictures whose roots fade in from nothing, dense cards under sparse ones over a dark inner layer, a scalp that stays skin, a hair line of single hairs, smooth normals, cards that cross, lower levels that do not go bald, triangles and engine settings. Use when a character or creature needs hair, a fringe or fur tufts, or when hair looks like clay, carved wood, leaves, a helmet, noodles or a wig, when black gaps, dark crumbs, square ends, a painted cap or a bald spot show. Brows, lashes, stubble, moustache and beard are in marmor-facial-hair.
---

# Hair: Cards That Read as Hair

**What one sees must be fine single hairs. What gives the shape must be big locks.** Miss the first and hair looks like clay or wood; miss the second and it looks like fur or a wig.

Order: plan the locks, draw the strands, close the ground with a dark layer, lay dense cards over every lock, sparse ones over these, the hair line last. After every layer look at it beside the reference with the same camera, from 1.5 m and from 40 cm, also from behind, both sides, above and below.

All numbers come from one short cut (man, side-swept fringe, drawn from four views) built four times until it matched, unless a source is named.

## 1. Which Method

| Method | Good for | What went wrong when we used it alone |
|---|---|---|
| Sculpted mass, solid locks | Figurines, clean cartoon styles, far levels | From 1.5 m it was clay, with strand lines carved in it was wood or rope |
| Cards only | Long and wavy hair, realism | Scattered evenly they gave a bowl cut: no locks, no silhouette |
| **Both: slim dark bodies inside, cards as the visible layer** | Short and medium cuts, semi-realistic heroes | This is the one we kept |

For the middle way build the mass first in grey, without any picture, and compare outlines. Ours met the drawing with 90 to 97 % overlap before the first strand was drawn. A wrong silhouette never gets better through strands.

**The coat of an animal is not a haircut.** Short fur is sculpted lock by lock and baked, with a few solid tufts for the outline: `marmor-organic`, section 8. Cards only for its mane.

## 2. Plan the Cut

On the picture, before any card:

- **The big locks.** A short man's cut has 20 to 35. Trace each one by hand: 3 to 5 points from root to tip, a half width, a group (lies close, swept, fringe, stands off). Find a tip in two views, so that its depth is measured and not guessed.
- **The whorl.** All hair turns away from it. It is off the middle on almost everybody.
- **The hull:** how far the outside of the hair stands off the skull, measured every 12 degrees. Ours: 1.9 cm on top, 2.2 over the forehead, 1.1 above the ears, 0.3 at the nape.
- **The flow** between the locks: 20 arrows and the locks themselves, smoothed to one direction for every place on the head.
- **The hair line** as a closed curve. "cm inside this line" is the number that decides which kind of card may stand where. Its height is about the length of the nose above the brows ([Sosa](https://80.lv/articles/making-hair-and-beards-for-aaa-games)).

## 3. The Strand Pictures

Save as `strips.py`; it writes `strands.png` with one dark, two dense and one sparse strip.

```python
import numpy as np; from PIL import Image; from scipy.ndimage import gaussian_filter as blur
R = np.random.default_rng(3); S = 3                                     # drawn three times too large
def strip(w, h, n, floor=0, start=0.32, ends=(0.62, 1.0), gather=0.55, spread=0.20, width=(0.45, 0.95), tone=1.0):
    """One card: n single hairs, each with its own root, end, width (half, in px of the finished picture) and brightness."""
    H, W = h * S, w * S; C = np.zeros((H, W, 3)); A = np.zeros((H, W)); Z = np.full((H, W), -9.0)
    root, mid, tip = (np.array(c) / 255 for c in ((43, 30, 21), (75, 55, 39), (88, 66, 46)))
    for i in range(floor + n):
        low = i < floor; a, e = start * R.random() + 0.1 * low, R.uniform(*ends) * (0.86 if low else 1); y = np.arange(int(a * H), int(e * H)); t = (y - y[0]) / len(y)
        x0 = R.normal(0, spread); bend, phase = R.normal(0, 0.03), R.uniform(0, 6); x = (0.5 + x0 * (1 - gather * (y / H) ** 1.5) + bend * np.sin(3 * t + phase)) * W
        half = (1.5 if low else R.uniform(*width)) * S * np.clip((1 - t) / 0.4, 0, 1) ** 0.65 + 0.3; z = -1 if low else R.random(); k = tone * (0.75 if low else R.uniform(0.8, 1.2))
        clear = np.clip(t / 0.22, 0, 1) ** 1.3 * np.clip((1 - t) / 0.12, 0, 1)              # nothing at the root, all there after a fifth of the hair
        c = (root + (mid - root) * np.clip(y / H / 0.3, 0, 1)[:, None] + (tip - mid) * np.clip(y / H / 0.7 - 0.4, 0, 1)[:, None]) * k
        for o in range(-6, 7):
            px = x.astype(int) + o; ok = (np.abs(px + 0.5 - x) < half) & (px >= 0) & (px < W); ok[ok] &= z >= Z[y[ok], px[ok]]; Z[y[ok], px[ok]] = z; C[y[ok], px[ok]] = c[ok]; A[y[ok], px[ok]] = clear[ok]
    f = lambda q: q.reshape(h, S, w, S, -1).mean((1, 3)); return f(C * A[..., None]), f(A)[..., 0]
def sheet(strips, mean, name):
    """Side by side, one mean brightness for all strips of a kind, hair colour under the empty places too."""
    out = [(c * m / (c.mean(-1).sum() / a.sum()), a) for (c, a), m in zip(strips, mean)]; C, A = np.hstack([c for c, _ in out]), np.hstack([a for _, a in out]); D, w = C.copy(), A.copy()
    for g in (2, 6, 20, 60): b, bw = np.stack([blur(D[..., i], g) for i in range(3)], -1), blur(w, g); u = np.clip(1 - w, 0, 1) * np.clip(bw * 50, 0, 1); D += b / np.maximum(bw, 1e-6)[..., None] * u[..., None]; w += u
    Image.fromarray((np.dstack([D / np.maximum(w, 1e-6)[..., None], A]) * 255 + 0.5).clip(0, 255).astype(np.uint8), "RGBA").save(name)
if __name__ == "__main__":
    dark = strip(128, 1024, 500, 260, start=0.2, ends=(0.7, 1), gather=0.1, spread=0.28)    # closed: inner body and mass
    dense = [strip(128, 1024, n, 60) for n in (170, 150)]; thin = strip(128, 1024, 34, spread=0.26, gather=0.3)
    sheet([dark, *dense, thin], (0.15, 0.186, 0.186, 0.205), "strands.png")
```

What matters in it, and what it looked like otherwise:

- **Every hair has a root and an end of its own.** Roots lie scattered over the first third of the strip and the opacity of each hair climbs from 0 to 1 over its first fifth. Seen from outside, no strip shows where it begins. A strip that starts with full opacity gives square ends, the plainest mark of bad hair.
- **Hairs of 0.07 to 0.17 mm:** a half width of 0.45 to 0.95 px at about 130 px per cm. Ours were four times thicker at first and looked like rope.
- **Many in the middle, few at the sides.** The edge of a card must be single hairs.
- **Almost no relief and no drawn shade beside every hair.** Both together carve wood. Roughness 0.65.
- **Tone varies from hair to hair by 20 %, not from bundle to bundle.** Painted light stripes read as bark or yellow straw. If a lock should shine, make the whole card lighter in one soft zone, by a quarter.
- **All strips of a kind share one mean brightness,** or cards show as tiles.
- **Hair colour lies under the empty places too,** or a pale rim shows.
- **The picture must fit the length of the card.** A strip for 6 cm squeezed onto a card of 1 cm turns into a dark crumb. For short hair use longer cards that *carry* short hairs (roots spread over 60 to 80 % of the strip).

Take the colours from the reference: the middle of its hair is the colour of the strands, its darkest tenth the colour of the inner layer. Strips for a whole head in one 2048 picture:

| Strip (px) | How many | For |
|---|---|---|
| closed, dark (256 x 1024) | 2 + 2 | the mass on the head, the inner bodies |
| short hairs all along (256 x 1024) | 2 | temple, sideburn |
| dense card (128 x 1024) | 6, 2 with a soft light zone | the visible layer |
| sparse card (128 x 1024) | 4 | over it |
| short points, single short hairs (128 x 512) | 4 + 4 | hair line |
| one to three hairs (64 x 1024) | 4 | strays |

## 4. Cards on a Head

A card is drawn flat first, on its strip of the picture, so that `uv_project` gives it exact UVs. `set_position` then bends it onto the head. Three locks, each of one dark inner card, five dense and two sparse ones:

```marmor
# Three locks on a scalp of radius 1. A card is drawn flat first, on its strip of the picture, and then bent onto the head
turns = [-40, 0, 38]; arcs = [58, 50, 62]                        # degrees: where a lock starts round the crown, how far it falls
def curl(a, b, r, side) = (r*sin(rad(a))*cos(rad(b)) + side*cos(rad(a)), -r*cos(rad(a))*cos(rad(b)) + side*sin(rad(a)), r*sin(rad(b)))
def lock(s) = 0.55 + 1.7*s*(1 - s) - 0.52*s*s*s*s                # share of the width along the way: full in the middle, a point at the end
# l: lock, u: -0.5..0.5 across the card, s: 0 root .. 1 tip, x: place on the lock -1..1, lift: height, half: half width of the card
def path(l, u, s, x, lift, half) = curl(turns[l] + 24*s*s, 66 - arcs[l]*s, 1 + (0.06 + lift)*sin(pi*min(1, 0.12 + 0.72*s)) - 0.05*x*x*lock(s), x*0.13*lock(s) + u*2*half*(1 - 0.75*s*s))
def card(strip) = polyhedron([(l + (strip + 0.02 + 0.96*j)/4, 0.998 - 0.996*i/8, 0) for l in range(3) for i in range(9) for j in range(2)],
    [[18*l + 2*i, 18*l + 2*i + 2, 18*l + 2*i + 3, 18*l + 2*i + 1] for l in range(3) for i in range(8)]) | uv_project("view", view="top", orthographic=true)
_hull = sphere(1.12, segs=32) | smooth()
def hair(p) = p | smooth() | data_transfer(_hull, data=["normals"], loop_mapping="polyinterp_nearest", mix_factor=0.7)
  | mat("hair", color_map="strands.png", roughness=0.65, alpha_mode="mask", alpha_cutoff=0.35, double_sided=true)
scalp = sphere(1, segs=48) | smooth() | mat("skin", color="#C9A489", roughness=0.6)
# below: a dark, slim inner layer in the shade; over it five dense cards, over these two thin ones
hair_0 = card(0) | set_position("path(floor(x), (x - floor(x))*4 - 0.5, 1 - y, 0, -0.035, 0.11)") | hair()
hair_1 = card(1) | set_position("path(floor(x), (x - floor(x))*4 - 1.5, 1 - y, -0.8, 0, 0.075)") | hair()
hair_2 = card(2) | set_position("path(floor(x), (x - floor(x))*4 - 2.5, 1 - y, 0.75, 0.005, 0.075)") | hair()
hair_3 = card(2) | set_position("path(floor(x), (x - floor(x))*4 - 2.5, 0.97 - 0.97*y, -0.35, 0.02, 0.08)") | hair()
hair_4 = card(1) | set_position("path(floor(x), (x - floor(x))*4 - 1.5, 0.94 - 0.92*y, 0.4, 0.025, 0.08)") | hair()
hair_5 = card(1) | set_position("path(floor(x), (x - floor(x))*4 - 1.5, 1 - 0.8*y, 0.05, 0.04, 0.07)") | hair()
hair_6 = card(3) | set_position("path(floor(x), (x - floor(x))*4 - 3.5, 1.04 - y, -0.55, 0.06, 0.09)") | hair()
hair_7 = card(3) | set_position("path(floor(x), (x - floor(x))*4 - 3.5, 1.02 - 0.9*y, 0.6, 0.065, 0.09)") | hair()
```

- **All cards of a lock run together in its last third** (`lock`), and each card gets narrower as well. Then a lock ends in a point of hairs. Cards that keep their width end in a brush.
- **The dark inner layer is slimmer (80 %) and 2 mm lower** than the lock, ends at 80 % of its length, and is only ever seen through gaps.
- **Dense, then sparse.** 3 to 6 dense cards side by side over the round back, a second shorter dense layer, 2 or 3 sparse ones 1 mm higher, 1 or 2 strays that cross to the neighbour. Sources use 2 to 4 cards per clump ([80.lv](https://80.lv/articles/tips-tricks-on-hair-for-games/)); under cut-out edges we needed more.
- **Normals from a smooth hull** (`data_transfer`, mix 0.6 for free locks, 0.85 for all that lies close). Cards with their own normals sparkle and show every edge.
- **4 to 9 rows per card,** closer where it bends. One quad across is enough for narrow cards.
- **Strands that stand off** (whorl, flicks): no inner body, 3 thin cards turned 35 to 85 degrees against each other, at most 5 mm wide together, the first third flat in the hair around, different lengths, tips that part. One thick curl reads as a horn, several from one root as a palm tree.
- **The whorl** is a fan: cards that begin with nothing at one point and turn outwards, dark sheets deep below. Crossing cards there look woven.

### What our cut is made of

1,599 cards, 16,528 triangles, sizes in cm:

| Layer | Cards | Triangles | Full width | Length |
|---|---|---|---|---|
| One connected ground sheet (section 7) | 1 | 500 | | |
| Closed dark mass, also under temple and sideburn | 272 | 2,570 | 2 to 2.9 | 3 to 6.5 |
| Sides and back: long dense and sparse cards along the flow | 253 | 3,040 | 1.2 | 6 |
| Hair line, sideburn, behind the fringe | 677 | 3,650 | 0.8 to 1 | 1.2 to 5 |
| Whorl | 48 | 460 | 0.9 to 2.5 | 3 to 5 |
| 33 traced locks | 348 | 6,300 | 0.9 | 4 to 12 |

## 5. Scalp and Hair Line

**The scalp is skin.** Do not paint a cap in hair colour. Its edge shows through every hair line as a blotchy strip, and no card hides it. Paint what a shaved head shows: faint short strokes (0.3 mm wide, four in five mere dots, the rest up to 2 mm long, dark brown at an opacity of 0.6) that thin out over 1 to 1.5 cm across the line, and a soft shade that begins 1 cm inside. The dark mass closes the head, not the paint.

From inside to outside:

1. The dark mass ends 1 cm inside the line, 1.6 to 1.9 cm in front, where one looks under the fringe.
2. Dense cards run from 1.7 to 4.6 cm inside down to the line. Leave a card out when the line would cut it to less than a third.
3. **Temple and sideburn are one closed dark shape down to 4 mm from the line.** Only the edge breaks up.
4. Over the edge a row of short points: cards of 1.4 to 1.9 cm with 16 to 30 loose hairs, whose tips pass the line by 1 to 6 mm. Their roots lie well inside, under the others.
5. A last row of single short hairs where the hair grows over the line (forehead, nape).

**Lay these cards on the finished skin, not on the modelling cage.** At the temple the smoothed skin stood 1.3 mm in front of the cage and cut the cards off in straight lines. Measure it on the exported file.

## 6. Cards That Cross

Strict mode refuses sheets that cross inside one part. Different parts may cross. Test all pairs (does an edge of one pass through a triangle of the other, with 0.02 cm to spare?) and colour the graph, the card with the most coloured neighbours first; each colour becomes a part. 1,599 cards gave 46 parts. `game_ready(groups=[("hair", ["head_hair_*"]), ...])` makes one mesh and one draw call of them.

## 7. Lower Levels

Look at every level from the front, the side and above, at the size it is used.

`game_ready` leaves out whole cards and widens the rest. It takes the same share from every *kind* of name (`head_hair_mass_1` and `head_hair_mass_2` are one kind). With all cards in one kind the small cards of the temple went first and level 2 had bare patches at the temple and the crown. So:

- **Name the closed mass apart** (`head_hair_mass_*`). It then thins out by itself and keeps the head closed.
- **Give the mass few triangles for much ground:** cards of 2 to 3 cm width with 6 to 10 triangles. That was not enough by itself: levels 2 and 3 still showed skin.
- **One connected sheet under everything, with a name of its own** (`head_hair_ground_1`). The last card of a kind is never dropped, so this one stays in all levels. Ours runs from the whorl to 5 mm inside the hair line, 36 sectors and 7 rings, on the dark strip, whose tips fray its edge; its corners stay below 60 % of the thickness of the hair, or its facets show on the outline. It cost 504 triangles and cured every bare patch: nobody sees it near by, it carries the head far away.

Ours: 16,528, 7,824, 3,398 and 1,962 triangles at shares of 1, 0.45, 0.18 and 0.09. All four keep the outline of the cut; the thin flicks go at level 2.

## 8. Engine

- **Cut-out, not blend.** `alpha_mode="mask"` sorts correctly and casts shadows. We rendered the hair line both ways: at 40 cm the difference was hardly visible. Judge with the cut-out from the start: with a blended preview our temple looked finished and was a row of dark tufts in the file.
- **Unity, URP Lit:** *Alpha Clipping* with *Threshold* 0.35, *Render Face* Both. In the import of the picture switch on *Preserve Coverage* with the same *Alpha Cutoff*, or hair gets thin at a distance.
- **Bones:** short hair is rigid on the head. A fringe or ponytail over about 8 cm wants 2 or 3 bones (rule of thumb).
- **Helmets:** give the hair a mesh of its own that can be switched off; keep brows and lashes in another one.
- **Triangles:** 5,000 to 20,000 for a hero is usual ([yelzkizi.org](https://yelzkizi.org/real-time-hair-for-aaa-games/)). Ours has 16,000.
- **Preview** in `iso+photo`, not in the plain studio view, which draws a line round every card.

## 9. When It Does Not Look Right

| One sees | Cause | Cure |
|---|---|---|
| Clay, tentacles, slates | Solid locks are the visible surface | Bodies slimmer, lower and darker; cards on top |
| Carved wood, rope | Thick strands, relief and shade on each | 0.07 to 0.17 mm, hardly any relief |
| Yellow stripes, bark, shingles | Light streaks painted per strip | Tone per hair; one soft zone |
| Square starts and ends | Opacity starts at 1; all hairs begin on one line | Section 3, first point |
| Dark crumbs, scales | A long picture on a short card | Longer card with short hairs in it |
| Blotchy strip, sticker, wig | Painted cap; a sharp hair line | Scalp as skin, five rows of section 5 |
| Bowl cut | Cards scattered evenly | Trace the locks |
| Horn, palm tree, woven knot at the crown | One thick curl; tufts from one stem; crossing sheets | Thin strands from different roots; a fan |
| Bright gaps at the outline | Sparse cards alone against the sky | Dense cards at the outline, sparse ones above |
| Black from below or from the side | One looks under cards that stand off | Lay them closer, root low and tip down; normals from the hull |
| Pale rim | Light colour under the empty places | Hair colour everywhere |
| Bald patches far away | Lower levels lost the small cards | Section 7 |

## Sources

Volume and hair line first, growth direction, layers, opacity that fades at the roots: [Aleksandr Sosa, Making Hair and Beards for AAA Games](https://80.lv/articles/making-hair-and-beards-for-aaa-games). Dense base, then sparser: [Tips & Tricks on Hair for Games](https://80.lv/articles/tips-tricks-on-hair-for-games/), [Techniques for Game Character Hair](https://80.lv/articles/techniques-for-game-character-hair-creation), [Creating Hair for Real-Time Characters](https://80.lv/articles/creating-hair-for-real-time-game-characters/). Chunks and silhouette first: [Sculpting Stylized Hair](https://80.lv/articles/guide-sculpting-stylized-hair-in-zbrush/), [Airship Images](https://80.lv/articles/airship-images-making-haircuts-for-game-characters), [sculpt, curves, cards](https://80.lv/articles/creating-the-witcher-inspired-semi-realistic-character-with-zbrush). Unity: [texture import](https://docs.unity.com/en-us/engine/6000.0/manual/materials-and-shaders/textures/textures-reference/texture-type-default), [URP Lit](https://docs.unity.com/en-us/engine/6000.0/manual/materials-and-shaders/built-in/shaders-in-universalrp/reference/lit-shader). Not tested here: long, curly and tied hair, fur.
