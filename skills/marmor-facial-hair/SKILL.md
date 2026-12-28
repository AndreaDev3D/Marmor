---
name: marmor-facial-hair
description: Eyebrows, eyelashes, stubble, moustache, short boxed beard and full beard in Marmor - brows as painted hairs with low cards on top and never as a filled shape, lashes that follow a blink, stubble as a faint field with fine grain and single painted hairs, beards as layers of short curved cards from a closed floor to loose hairs, where hair grows and where it does not, lengths, angles, strand pictures that fit short cards, a soft cheek line, face keys. Use when a face needs brows, lashes, stubble, a moustache, a beard or side whiskers, or when a beard looks like scales, a sticker, a sponge or a glued-on mask, brows look drawn with a pen or tear in an expression, or stubble looks like noise. Hair on the head is in marmor-hair.
---

# Facial Hair: Brows, Lashes, Stubble, Beards

Read `marmor-hair` first: strand pictures, cards, normals and crossing sheets are explained there. This page has what is different on a face: hair is short, thick, curved, grows only in certain places, and moves with the skin.

| Kind | Made of |
|---|---|
| Stubble up to 2 mm | Paint alone: a faint field, fine grain, single hairs |
| Brows | Painted shadow and painted hairs, low cards on top |
| Lashes | Cards |
| Moustache, beard of 5 mm and more | Cards in 3 to 4 layers over a dark floor |

Everything here was built and rendered on one male head, 25 cm from chin to crown; numbers from elsewhere are marked with their source.

## 1. Where Hair Grows

Trace the bands on the reference in the front and the side view. Without one, this is the pattern of an adult man:

- **Moustache:** from the groove under the nose outwards, round the corner of the mouth and down to the chin. The groove itself is thin.
- **In front of the ear** a band of about 2 cm, along the edge of the jaw to the chin.
- **Thin or bare:** both sides below the lower lip beside the small tuft in the middle, the ball of the chin on some, the cheek above a line from the ear to the corner of the mouth, the neck below a line two fingers above the larynx.
- **Hairs per cm²** ([keratin.com](https://www.keratin.com/hair-biology/beard-hair-biology-structure-density-growth-rate)): upper lip 80 to 110, chin 70 to 120, cheek 20 to 80. They are 0.09 to 0.23 mm thick, about twice a hair of the head, and leave the skin at 31 to 59 degrees; on the neck they lie almost flat.
- **Direction:** down in front of the ear, down and forward along the jaw, forward under the chin, outwards and down from the middle of the upper lip.

## 2. Stubble

Paint alone, from wide to fine. Look at it at the size of the final picture: at half the size the single hairs are thinner than a pixel and vanish.

1. **One broad, faint field** over the whole area of the beard, from the sideburn along the jaw to the chin and the lip: grey brown, brush of 1.6 cm with full falloff, opacity 0.27.
2. **A soft deeper shade** along the moustache and the jaw (section 1): 1.45 cm, opacity 0.24.
3. **Fine grain** over the same field: `mask="noise", scale=0.042, amount=0.33, softness=0.25`, dark grey brown, opacity 0.36. It carries the look from 40 cm on.
4. **Single hairs** on top: 5,200 dots 0.3 mm wide, one in ten a stroke of 0.25 to 0.6 mm, opacity 0.52, scattered by a bell curve round both bands. They break the evenness of the grain.

What went wrong before:

- **Grain at 0.5 plus a second dark grain on lip and chin** looked like dirt.
- **Shade and single hairs without grain** left clean skin with stray pepper on it.
- **Two strokes side by side** showed as two stripes; a stroke that began at a tenth of its radius drew a pencil line in front of the ear. Paint the area as a net of strokes and start every stroke at half its radius or more.

Limits: a material holds 64 layers of paint, a layer 2,000 points. Dots cost one point, strokes two. The pressure of a point scales its radius.

## 3. Brows

- **Never a filled shape.** It reads as a sticker at once. Paint a soft shadow (radius 0.46 cm, opacity 0.92, nearly as dark as the hairs), then 300 single hairs per brow, three quarters dark, one quarter lighter, 0.35 to 0.75 cm long and 0.4 to 0.5 mm wide.
- **The hair turns along the brow:** upright at the nose (82 degrees), 38 after an eighth of its length, 14 to 20 in the middle, down to -36 at the outer end. The upper edge lies flatter than the lower one.
- **Shadow as dark as the hairs.** With a lighter one (opacity 0.8) every hair stood out as a speck once a game renderer cut it hard. Look at the brow in a real-time renderer, not only in a ray tracer.
- **Cards on top, few and low:** 5 rows, 71 per side, 3 to 9 hairs each, 0.6 to 0.95 cm long and 3.4 mm wide, at most 1.5 mm above the skin, so that the brow has a rim of real hairs from the side.
- **Lay them on the finished skin.** Along our brow it stood up to 2 mm in front of the modelling cage, at the outer end 5 mm. Hairs laid on the cage were buried and left holes. Measure the skin on the exported file.

## 4. Lashes

- **Upper:** 13 cards per eye of 3 to 7 hairs, 0.5 to 0.7 cm, swinging down first and then up, longer towards the outside.
- **Lower:** leave them out unless the reference shows them. Sparse short ones look like stitches.
- Build them from the line of the lid, so they follow when the lid is edited.

## 5. A Beard

We built a short boxed beard with moustache: 1,657 cards, 11,014 triangles, one picture of 1024 px.

| Layer | Cards | Length (cm) | Angle to the skin | Full width (cm) |
|---|---|---|---|---|
| Floor, dark, closed | 421 | 1.0 to 1.8 | 7 to 10 | 1.0 |
| Dense clumps | 497 | 0.9 to 1.9 | 30 to 42 | 0.9 |
| Loose, single hairs | 229 | 0.7 to 2.1 | 46 | 0.95 |
| Edge over the cheek line | 198 | 1.0 to 1.3 | 12 | 0.7 |
| Moustache in 4 layers of its own, and its edge | 297 | 0.65 to 1.25 | 8 to 30 | 0.7 |
| Tuft under the lip | 15 | 0.9 to 1.35 | 14 | 0.6 |

**Length by place:** chin 1.75 cm, corner of the jaw 1.0, cheek 0.85, sideburn 0.5; half of that at the edges. The tips stand 2 mm above the skin in the median; the highest twentieth, on the chin, over 8 mm.

### The strand picture is the point

The first try had one kind of strip, 4 cm long in the picture, on cards of 0.6 cm. On the chin it was a beard; on the cheeks it was fish scales. **Cards get shorter, hair in the picture must not get squeezed.** Two kinds of strips cure it:

- **Clump:** hairs run through the whole strip. For cards of 1 cm and more.
- **Short hairs:** roots along 76 % of the strip, each hair only 22 to 42 % as long. On cards of 1.5 cm this gives hairs of 3 to 6 mm: cheeks, sideburns, tuft under the lip, first layer of the moustache.

Further: hairs one and a half times as thick as on the head ([Sosa](https://80.lv/articles/making-hair-and-beards-for-aaa-games) gives the same ratio), each with a bend of its own (up to a tenth of the strip's width, a sixth for loose ones), tone from hair to hair by 25 %. A hair that would leave the strip must turn back; clipped at the edge it runs along it as a straight line.

With `strips.py` from `marmor-hair` in the same folder this writes `beard.png` (short hairs, clump, loose, edge):

```python
from strips import *
# short beard: thicker, curlier hairs than on the head; "short": many short hairs with roots all along the strip
def beard(w, h, n, floor=0, start=0.4, ends=(0.6, 1.0), own=None, curl=0.10, width=(0.85, 1.45), tone=1.0):
    H, W = h * S, w * S; C = np.zeros((H, W, 3)); A = np.zeros((H, W)); Z = np.full((H, W), -9.0); root, tip = np.array((43, 30, 21)) / 255, np.array((95, 72, 50)) / 255
    for i in range(floor + n):
        low = i < floor; x0 = R.uniform(0.08, 0.92); a = start * R.random(); e = min(0.99, a + R.uniform(*own)) if own else R.uniform(*ends) * (1 - 0.25 * abs(2 * x0 - 1))
        if e - a < 0.12: continue
        y = np.arange(int(a * H), int(e * H)); t = (y - y[0]) / len(y); swing, wave, phase = R.normal(0, curl), R.normal(0, curl / 2), R.uniform(0, 6)
        x = (0.5 + 0.48 * np.tanh((x0 - 0.5 + swing * t ** 1.8 + wave * (np.sin(5 * t + phase) - np.sin(phase))) / 0.48)) * W      # tanh: a hair turns back before the edge of the strip, it never runs along it
        half = (2.4 if low else R.uniform(*width)) * S * np.clip((1 - t) / 0.38, 0, 1) ** 0.65 + 0.3; z = -1 if low else R.random(); k = tone * (0.72 if low else R.uniform(0.75, 1.35)); clear = np.clip(t / 0.22, 0, 1) ** 1.3 * np.clip((1 - t) / 0.1, 0, 1)
        c = (root + (tip - root) * t[:, None]) * k
        for o in range(-8, 9):
            px = x.astype(int) + o; ok = (np.abs(px + 0.5 - x) < half) & (px >= 0) & (px < W); ok[ok] &= z >= Z[y[ok], px[ok]]; Z[y[ok], px[ok]] = z; C[y[ok], px[ok]] = c[ok]; A[y[ok], px[ok]] = clear[ok]
    f = lambda q: q.reshape(h, S, w, S, -1).mean((1, 3)); return f(C * A[..., None]), f(A)[..., 0]
sheet([beard(160, 512, 210, start=0.76, own=(0.22, 0.42), curl=0.05), beard(160, 512, 140, 45), beard(160, 512, 26, curl=0.17, start=0.35), beard(160, 512, 13, start=0.62, own=(0.25, 0.5), curl=0.035)], (0.155, 0.17, 0.20, 0.14), "beard.png")
```

Stubble as paint and a small beard on a ball, to see the parts work together:

```marmor
# A chin of radius 1 with stubble as paint, and beside it a short beard of three layers and an edge
def rnd(i) = sin(i*78.233)*43758.5 - floor(sin(i*78.233)*43758.5)
def pos(a, b, r) = (r*sin(a)*cos(b), -r*cos(a)*cos(b), r*sin(b))
def dot(i, l) = pos(-0.15 + 0.7*rnd(i)**0.75*cos(rad(360*rnd(i + 0.5))), 0.55*rnd(i)**0.75*sin(rad(360*rnd(i + 0.5))) - l, 1)      # dense in the middle, thinning out
_hairs = [[dot(i, 0), dot(i, 0.003 + 0.02*rnd(i + 0.3)**4)] for i in range(500)]
chin = sphere(1, segs=64) | smooth() | mat("skin", color="#C9A489", roughness=0.6)
  | paint("#8A7768", stroke=[pos(-0.15, 0.3, 1), pos(-0.15, -0.3, 1)], radius=0.55, falloff=1, opacity=0.4)
  | paint("#3E3733", stroke=[pos(-0.15, 0.3, 1), pos(-0.15, -0.3, 1)], radius=0.55, falloff=0.9, mask="noise", scale=0.014, amount=0.33, softness=0.25, opacity=0.4)
  | paint("#4C3D33", stroke=_hairs, radius=0.006, falloff=0.6, opacity=0.6, snap=true)
  | bake(resolution=2048)
# the beard: rows of short cards, each rises from the skin and leans down over the next row. o: 0 or 1, every second column is a part of its own, so no two cards of a part cross
rows = 9; cols = 6; n_ = rows*cols
def place(n, u, s, o, half, len, rise, up=0) = pos(1.55 + ((n - cols*floor(n/cols)) + 0.5*o - 2.75)*0.28 + 0.05*rnd(n + 7*o) + u*2*half*(1 - 0.35*s), 0.42 + up - 0.1*floor(n/cols) + 0.09*rnd(n - cols*floor(n/cols) + 31*o + 0.5) + 0.05*rnd(n + 50*o) - len*(0.85 + 0.3*rnd(n + 9))*s, 1.004 + rise*s**0.7)
def cards(strip) = polyhedron([(n + (strip + 0.02 + 0.96*j)/4, 0.998 - 0.996*i/4, 0) for n in range(n_) for i in range(5) for j in range(2)],
    [[10*n + 2*i, 10*n + 2*i + 2, 10*n + 2*i + 3, 10*n + 2*i + 1] for n in range(n_) for i in range(4)]) | uv_project("view", view="top", orthographic=true)
def hair(p) = p | smooth() | data_transfer(_hull, data=["normals"], loop_mapping="polyinterp_nearest", mix_factor=0.6)
  | mat("beard", color_map="beard.png", roughness=0.65, alpha_mode="mask", alpha_cutoff=0.35, double_sided=true)
_hull = sphere(1.1, segs=32) | smooth()
beard_a0 = cards(0) | set_position("place(floor(x), (x - floor(x))*4 - 0.5, 1 - y, 0, 0.11, 0.26, 0.02)") | hair()
beard_a1 = cards(0) | set_position("place(floor(x), (x - floor(x))*4 - 0.5, 1 - y, 1, 0.11, 0.26, 0.03)") | hair()
beard_b0 = cards(1) | set_position("place(floor(x), (x - floor(x))*4 - 1.5, 1 - y, 0, 0.09, 0.24, 0.09)") | hair()
beard_b1 = cards(1) | set_position("place(floor(x), (x - floor(x))*4 - 1.5, 1 - y, 1, 0.09, 0.24, 0.11)") | hair()
beard_c0 = cards(2) | set_position("place(floor(x), (x - floor(x))*4 - 2.5, 1 - y, 0.5, 0.10, 0.30, 0.15)") | hair()
beard_e0 = cards(3) | set_position("place(floor(x), (x - floor(x))*4 - 3.5, 1 - y, 0.5, 0.12, 0.26, 0.015, 0.07)") | hair()
```

### Rules that held

- **Floor first.** Without a closed dark floor skin shows between the hairs and the beard looks mangy.
- **The cheek line is soft:** cards of 8 to 13 single hairs reach 1.6 mm over the line; the dense layers begin 2 to 4 mm inside it. Too thick roots and a hard line are the usual beginner's faults ([Galea](https://hackmd.io/@hannahgalea/ByvqY9Ps2)).
- **A boxed beard** has a straight cheek line and a clean neck line just behind the edge of the jaw. For a natural one let both thin out over 1 to 2 cm.
- **The moustache** is parted in the middle. Its cards start under the nose and run outwards; they end above the red of the lip.
- **Normals** from the skin, mixed 0.45 to 0.8, the closer to the skin the more.
- **A full beard** (4 cm and more) we did not build. After Sosa: three layers over the whole jaw, thicker and curvier strips than on the head, the volume sculpted first.

## 6. Facial Hair and Face Keys

Brows, lashes and beard need the keys of the skin under the same names (`marmor-faces`).

- **Brows:** every point of a card moves like the skin below it.
- **Upper lashes** go with the edge of the lid and turn down by 55 degrees when the eye closes. Upper and lower lashes are two parts, or a full blink passes through itself.
- **Beard:** every card moves as a whole with the skin at its *root*. Moved point by point it stretches where the mouth opens.
- **Look at** blink, brows up, brows down, smile and open jaw, from the front and three-quarter.
- **Tested with ours:** open jaw (80 %) and a full smile hold without gaps. With fully pursed lips the cards move apart: a bare spot of 5 mm opened beside the mouth and the moustache parted in the middle. Put a second row of floor cards there if the character whistles or kisses.

## 7. When It Does Not Look Right

| One sees | Cause | Cure |
|---|---|---|
| Fish scales, shingles | A long strip on short cards | Strips with short hairs |
| Straight lines among the curls | Hairs clipped at the edge of the strip | Let them turn back |
| Mask, sticker | Hard edge, filled brow | Single hairs over the edge |
| Sponge, moss | All hairs one tone and one direction | Tone by 25 %, flow from section 1 |
| Moustache of tufts | Every card gathers to a point | Loose clumps, cards wider than their distance |
| Square tuft under the lip | A dense card with a visible root | Short hairs, three small rows |
| Dirt, or stray pepper on clean skin | Grain too strong, or none | Section 2, four layers |
| Brow with holes | Cards under the skin | Measure on the finished skin |

## Sources

[Aleksandr Sosa, Making Hair and Beards for AAA Games](https://80.lv/articles/making-hair-and-beards-for-aaa-games); [Hannah Galea, notes on a beard](https://hackmd.io/@hannahgalea/ByvqY9Ps2); [Beard hair biology](https://www.keratin.com/hair-biology/beard-hair-biology-structure-density-growth-rate); [A Man With Amazing Grooming](https://80.lv/articles/breakdown-creating-a-man-with-amazing-grooming).
