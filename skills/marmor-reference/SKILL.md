---
name: marmor-reference
description: Builds a Marmor model from a picture - concept art, a turnaround sheet, a blueprint, orthographic views, a product photo - and proves how well it matches. Teaches how to measure a drawing, choose the scale, resolve views that disagree, list the details, compare outlines in numbers with marmor fit, and compare the look by eye. Use when the user attaches or names a reference image and wants that object modelled, or says the model does not look like the picture, the proportions are off or details are missing.
---

# From a Reference Picture to a Model

A model that is close to the drawing and one that is right differ in measuring. Do not start modelling from an impression of the picture.

## 1. Save and Enlarge

1. Save the picture unchanged as `output/<asset>/reference/<what it shows>.jpg`. The model is judged against it later.
2. Read its size in pixels. Then cut out **each view and each detailed area** and look at them enlarged 2 to 4 times. A whole sheet at once hides switches, screws, gaps and lettering. Without an image tool, let PowerShell (`System.Drawing`), `sips`, ImageMagick or Python with Pillow do it.
3. Write down what every view shows and from which side. Labels such as "side" do not say left or right: look where the front points.

## 2. Measure

Set up one table before the first line of code:

| Step | How |
|---|---|
| Scale | A dimension printed on the sheet, a scale bar, or a part of known size (door 2 m, tyre 0.6 to 0.7 m, AA battery 50 mm, trigger guard 25 mm high). Then `px_per_unit = pixels / real size` |
| Origin | One pixel per view that is the model's zero: ground line and centre line |
| Conversion | Front view: `x = (px - ox) / s`, `z = (oy - py) / s`. Right side: `y = (px - ox) / s`. Left side: `y = (ox - px) / s`. Top: `x = (px - ox) / s`, `y = (oy - py) / s` |
| Features | Edges, holes, axles, steps, one row each: name, pixel, model coordinate |

- **Front faces -Y, up is +Z.** The views are named after the axis the camera stands on, as in Blender, not after the driver's hands: a side view with the nose pointing **left** is `view: "right"` (camera on +X, the car's own left), pointing **right** is `view: "left"`.
- Put the conversions into macros or into your generator script, and write coordinates as pixels where that helps: `SX(412)` can be checked against the picture later, `0.8317` cannot.
- **From about 20 parts on, let a small script write the model,** with every number in it a pixel of the sheet and one function per view that converts. A correction is then one pixel, and the scale one line. Keep the script beside the model.
- **Edges that two parts share use the same line** in that script, or gaps of half a pixel appear all over.

**When views disagree** (they often do on painted or generated sheets):
1. Compare the same length in two views, such as the wheelbase from the side and from the top.
2. Trust the view that agrees with a second one, then the larger and more detailed one. Usually that is the side.
3. Mark the other as `"informational": true` in the fit file, and tell the user which one you followed.
4. Before you give one up, look for the shape that satisfies both. A panel 98 px wide from above and 119 px from the front may simply lean.
5. For the overlay stretch the weaker view once to the landmarks of the stronger one (nose, axles, tail) and keep that corrected picture.

**A set of sheets (whole figure plus close-ups of its parts) rarely shares one scale.** The scale bars of the close-ups of one astronaut made his belt 96 cm wide on a body with 54 cm of room, and his jetpack 60 cm instead of 38. Measure every part on the sheet of the whole first, work out one scale per close-up from that (`part's width on the figure / its pixels on the close-up`), and ignore the printed bar. **Sizes and places from the whole, shapes and details from the close-up.** Say so to the user, and which sheet won.

**Sheets from an image generator** are cheap and good, when the request is exact:
- Ask for "exactly the same object in every view at the same scale", plain light, no perspective, and write the size in cm into the request. **Trust that number, not the scale bar in the picture;** the bar was wrong on both sheets we measured.
- Then ask for close-ups of the same object, with the first sheet attached, one area per picture.
- Such a sheet contradicts itself: a pickaxe had its latch on the blade in one view and on the point in the other. Follow the front view, write the guess down, and leave the wrong piece out of that view (`parts` in the fit file).
- **Give the size of the comparison figure as a share of the picture height** ("one fifteenth"). "Small" gives a third, and heights in metres are not understood.
- **Measure the finished sheet against its own figure.** Furniture and doors came out 1.3 to 1.7 times too big, animals half as large as real ones. Write the true sizes into a small text file beside the sheet and build from that.
- **For anything with a face ask for a second sheet of the head:** eyes, ears, nose, open mouth. The request names what must not appear as well ("no armour, no spikes, no scenery, labels only").
- Fantasy to leave out: straps, clips and pipes that hold nothing. Ask the user before you build them.
- **Save every picture the user gives into a `reference/` folder beside the model at once,** with a name that says what it shows. The next person has only the folder.

## 3. List the Details, Then Build in Passes

Write the list while looking at the enlarged pieces: every lamp, hinge, screw row, vent, hose, label, chip, stripe. Tick it off at the end; this is where "missing details" come from.

1. **Blockout:** only the big shapes, no paint. Fit the outline (section 4) before anything else.
2. **Secondary shapes:** panels, frames, openings.
3. **Details:** the list.
4. **Paint:** `marmor-texturing` skill. Colours and amount of wear from the picture, area by area.
5. **Moving parts, levels:** `marmor-game-assets` skill.

**What a picture costs you when you hurry:** in a blind comparison of twelve furnaces from one sheet (December 2026) the judges named the same things again and again: metal much darker or paler than on the sheet, square corner caps where the drawing has chamfered ones, a straight hopper instead of a tapered one, a missing gauge, a lid without hinges, a bare back. All of them were on the sheet and none needs more than a line. Read colours from the picture with a colour picker, name every material at the top of the script (`steel = mat("steel", color="#5C5F61", metallic=0.7)`, then `part | steel`), and compare your render with the sheet view by view against your list.

What the sheet does not show (back, underside, inside) you have to invent. Keep it plausible and plain, and **say in the hand-over what you invented**.

## 4. Compare the Outline in Numbers

Describe each view in a JSON file. The outline comes from traced points or from a black-and-white mask of the drawing (dark = object):

```json
{"image": "sheet.png", "tol_px": 4,
 "views": [
  {"name": "front", "view": "front", "crop": [0, 0, 600, 800], "origin_px": [300, 760], "px_per_unit": 600,
   "outline_px": [[120,760], [480,760], [480,250], [450,220], [372,220], [372,130], [228,130], [228,220], [150,220], [120,250]]},
  {"name": "side", "view": "left", "origin_px": [1035, 760], "px_per_unit": 600, "mask": "mask_side.png"}
 ]}
```
```text
marmor fit --ref ref.json --validate                       prints how pixels become coordinates: check one known point
marmor fit --ref ref.json model.marmor --out fit.png       exit code 4 = outside the tolerance
MCP: inspect({fit: "ref.json", tol: 4, out: "fit.png"})
```
```text
- front: IoU=0.975 H=30.0px (0.05m) mean=2.4px in-band=88.9% tol=±4px (±0.007m) FAIL
  #1 model +30.0px (+0.05m) outside at x=-0.1..0.1, z=1.1..1.1 (sheet px 228..372, 100..130; run 196px)
```

| Number | Meaning | Good |
|---|---|---|
| `IoU` | Shared area of model and drawing | 0.95 from the main side, 0.98 for simple shapes |
| `H` | The single worst distance | Whatever its `#1` line says is explained |
| `mean` | Average distance between the outlines | About 1 % of the object's size |
| `#1`, `#2` | Where it is wrong, in model coordinates | Work through these first, largest first |

The overlay picture shows the model outside the drawing in red and inside it in blue. Thin things (antennas, ladders, cables) can fail the strict band while everything is right; look before you "fix" them.

- **Mask of a drawing:** flood-fill the background from the corners with a tolerance; what is left is the object. Remove dimension lines and shadows. `"fill_holes": true` treats see-through frames as solid.
- **An ink line has a width.** The object ends in the middle of it. A mask that includes the whole line makes the model 1 to 2 px too fat all round.
- **Fit early and often.** On the blockout a wrong proportion is one number; after the details it is fifty.
- **Do not chase the last pixel** of a hand-drawn sheet. Say what is left and why.

## 5. Compare the Look by Eye

Render the same views as the sheet and put them next to it:

```text
marmor render --scene --view right --origin-px 1035,760 --scale 600 --size 1200x800 --out right.png model.marmor
marmor render --scene --view iso --size 1400 --out iso.png model.marmor
```

Ask in this order: Same silhouette? Same big proportions? Same number of things (bolts, slats, windows)? Same colours, and in the same places? Same amount of wear? Then go through the list from section 3.

## 6. A Photo or a Single Picture

Perspective makes sizes unreliable: near things look larger. Use known sizes, count repeated things (bricks, planks, tyre diameters along a car), and take ratios only between things at the same distance. Compare with the same kind of picture, from the eye point of the photo:

```text
marmor render --scene --eye 3,-4,1.6 --look 0,0,0.8 --fov 40 --size 1280x960 --out photo.png model.marmor
```

Say clearly that depth and the hidden sides are estimated.

## 7. Mistakes That Cost the Most

| Mistake | Instead |
|---|---|
| Modelling from the whole sheet at normal size | Enlarge every area first |
| Guessing the scale | One known dimension, written down |
| Mixing measurements from views that disagree | One leading view, the other informational |
| Details before the outline fits | Blockout, fit, then details |
| Much more rust and dirt than in the picture | Compare the paint area by area |
| Stripes and colour fields as decals that miss the edges | `imprint` the outline and paint `faces="tag:..."`. Let stripes run past the band and paint `"tag:band and tag:stripe"` |
| Checked at rest only | Every joint at both ends of its travel, before the paint |
| Not saying what was invented | List it when you hand the model over |
