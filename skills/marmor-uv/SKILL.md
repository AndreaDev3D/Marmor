---
name: marmor-uv
description: UV unwrapping and custom textures in Marmor. Teaches when a model needs an unwrap, where seams go, which projection or unwrap to use per shape, and how to make a supplied image (brick photo, PBR set, label, atlas, logo, painted texture) land the right way up, at its real size, on the right faces. Use when the user hands over a texture or picture for a model, says a texture is stretched, mirrored, upside down, blurry or shows seams, or asks for UVs, an unwrap, a UV layout to paint on, a lightmap, tiling, or a label on a bottle, box or sign.
---

# UVs and Custom Textures in Marmor

A UV map says which spot of a picture lands on which spot of the model. Command reference: `marmor spec --topic uv`, `--topic tiling` and `--topic materials` (MCP: `inspect({topic: "uv"})`). This file is about choosing, placing and checking.

## 1. Does this model need an unwrap?

| Situation | Do this |
|---|---|
| Only `smart_mat`, `paint`, `decal`, `text_decal` | Nothing. `bake()` and `game_ready()` make the UVs. |
| A logo or picture on one spot | `decal("logo.png", face="front", position=(0, 0.3), size=0.5)`, then `bake()`. No UVs. |
| A fine detail that repeats along a line on a large thing (seam, zip, weld, rivets) | No bigger texture: a strip on top with a small sheet, `uv_trim(..., along="grid")`. `marmor-environments`, section 3. |
| A very large grown thing (giant tree, whale) that looks blurred from near | No bigger texture: bake as usual, then `uv_along(LIMBS, size=2, map="detail")` and two or three small repeating pictures (section 4, "Detail maps"). |
| A tiling photo (brick, wood, metal) | Section 4: `uv_tile` or a `tile_sheet`. No unwrap. |
| Certain faces must show certain parts of an image (atlas, label sheet) | Section 5: `uv_fit`. No unwrap. |
| Someone paints the texture in Photoshop, Krita or Substance | Unwrap (section 3), export the layout, apply the painted file (section 6). |
| An image painted for UVs the model already has | Section 6, "Keep the UVs of a loaded model". |
| The engine bakes light into a lightmap | A second UV map without overlaps (section 6). `game_ready` makes one by itself when parts wear sheets. |

A decal is only as sharp as the baked texture. UVs show the file's own pixels, but the mesh needs an edge where the picture ends.

## 2. How a picture lands: the part that goes wrong most

Front faces -Y, up is +Z. "Upright" means the picture's top points up and text reads normally when you stand in front of that side. On top, "upright" means readable from the front.

**Default UVs** (what you get when you only add `color_map=`):

| Shape | Default result |
|---|---|
| `box` | Each side gets a different sixteenth of the picture. Front, back, left and right **lie on their side** (picture's top points to your left), the top is upside down. Never mirrored. In a 1024 px picture: front x 384-640, y 0-256; right, back, left below it in the same column; top x 640-896, y 256-512; bottom x 128-384, y 256-512. |
| `cyl`, `cone` | Side upright, once round, seam at the back, front in the middle. It uses only the **upper half** of the picture; the caps use two circles in the lower half (the bottom one mirrored). |
| `sphere` | Upright, once round, seam on the left (-X). The front shows the spot a quarter of the way across the picture. |
| `revolve` | Upright, once round, seam on the right (+X). The picture repeats every **1 model unit** of height, so in a `units("mm")` script every millimetre. |
| `loft`, `sweep` | Not mirrored. `loft`: upright, once round. `sweep`: the picture runs along the length. The flat ends show one colour. |
| `extrude2d`, `text3d` | The rim is **mirrored**, the flat faces show **one colour only**. Always use `uv_tile` or `uv_fit`. |
| `tube` | **Mirrored**; the picture runs along the length, evenly per path point and not per metre. Use `uv_tile`, or the hose recipe below. |
| `pipe`, `gear`, `thread`, `arc_tube` | No UVs. `mat(color_map=)` warns `textured faces have no UVs`; a `uv_tile` or `uv_fit` after it cures that. |

**After a UV command:**

| Command | front | right | back | left | top | bottom |
|---|---|---|---|---|---|---|
| `uv_tile(...)`, and `uv_fit("front")`, `uv_fit("back")`, ... | upright | upright | upright | upright | upright | top of picture to the back |
| `uv_project("cube", scale=1)` | upright | upright | **mirrored** | **mirrored** | upright | **mirrored** |
| `uv_project("view", view="front")` | upright | smeared | **mirrored** | smeared | smeared | smeared |
| `uv_project("cylinder")`, `("sphere")` | upright | upright | upright, seam | upright | smeared | smeared |
| `unwrap()`, `smart_project()` | turned by any angle, never mirrored: look before you trust it | | | | | |

- **Smeared** means one line of pixels pulled across the whole face. Limit the projection with `faces=`.
- `"cylinder"` shows a picture as tall as `2 * radius` (default radius 1). Add `scale_to_bounds=true` with `faces="side"` to fit it to the wall once. Leave out `axis="z"`: it moves the seam to the front.
- **Pixels count from the top left, UVs from the bottom left.** A pixel row `y` in an image of height `H` is `v = 1 - y / H`. Marmor writes `.glb` with the flip that glTF wants, so never flip an image yourself.
- **Tilted parts.** On a sloping plank, beam, pipe or can, `uv_tile`, `uv_fit` and `uv_trim` follow the part's own edges. Every other tilted face keeps "up" as in the world. To decide yourself, map first and then `rot`, or name the direction with `up=(x,y,z)`.
- **Map after shaping.** `mirror(x)` and `scale(-1,1,1)` mirror the picture too, `scale(2,1,1)` stretches it. The inside of a `shell()` is mirrored. Map after those steps.
- **UV commands with `faces=` move whole islands.** Faces that touch in the UV map count as one island: after a cube projection, `uv_transform(offset=(0.3,0), faces="front")` also moves the left and bottom sides. Project the face on its own first, or tear it off with `uv_rip("front", offset=(2,0))`.

## 3. Unwrapping: seams, method, packing

**Where seams go**, best first: edges nobody sees (back, underside, inside), hard edges (the light breaks there anyway), borders between materials, then one straight line that opens each tube. A seam breaks the picture, so keep it off the front and off smooth, visible skin.

| Seam | Command |
|---|---|
| Every hard edge | `seam("sharp")` |
| One line, for example down the back | `seam("path((0,0.4,0), (0,0.4,1))")`: the shortest way along edges between two points |
| Straight edges chosen by place | `seam("dir:(0,0,1) and y>0.39 and x>-0.01 and x<0.01")` |
| The outline of a region | `seam("boundary(z>0.68)")`; `"boundary(y<0)"` cuts a whole body into front and back |
| The borders of UVs you already have | `seams_from_islands()` |

`marked 0 edge(s)` in the log means the selector missed the mesh.

**Teeth, horns, claws, spikes, hoses that get baked:** `| hide_seams(toward=(x,y,z))`. `bake` and `game_ready` lay a part out themselves, and without this a tooth falls into four or more patches with thin stripes between them, on the front as well. With it every piece is opened by **one** cut on the side that looks to the point, and its closed foot is cut off along its rim. It holds for all levels of detail.

- **The point is where nobody stands:** the middle of the mouth for teeth, the middle of the head for horns, the palm for claws, the wall behind a pipe. By formula: `hide_seams(expr="smoothstep(0, 1, -nz)")`, 1 = nobody looks here (this one: the underside).
- **Pieces of one part must not touch.** Two teeth with overlapping roots are welded into one body, and that has no single line to open it. Leave a gap between the roots.
- For long parts only. A body with legs comes back as flat patches: cut it with `seam()`.
- Check: the log of `game_ready` counts the islands. Expect two to four for each tooth: the side in one, and small ones for the foot that hides in the gum.

```marmor
_place = [(-0.9,-0.25), (-0.35,-0.6), (0.35,-0.6), (0.9,-0.25)]
teeth = [tube([(x, y, 0), (1.05*x, 1.1*y, 0.5), (x, 0.9*y, 1.1)], r=[0.2, 0.17, 0.02], segs=16) for x, y in _place] | smooth()
  | hide_seams(toward=(0, 0.6, 0.5)) | mat("tooth", "#DCCFA8", 0, 0.24) | paint("#7A4E22", expr="0.85*smoothstep(0.5, 0.2, z + 0.3*(noise(x*4, y*4, z*2) - 0.5))")
game_ready(target_tris=400, texture_size=512, lods=[1, 0.5], name="teeth", collision="none")
```

| Method | Use it for | What we measured |
|---|---|---|
| `unwrap()` with no seams | Boxes and machine parts, quick and automatic | A small figure fell into 46 pieces: useless to paint on |
| `smart_project(margin=0.01)` | Hard-surface parts, small hidden parts | The figure in 18 pieces |
| `unwrap(method="conformal")` | Flat pieces, pipes, cones | Exact on anything that rolls out flat |
| `unwrap(method="angle")` | The normal choice for curved pieces with seams | Figure: angles off by 1.3 degrees, sizes off by 0.23 |
| `unwrap(method="minimum_stretch")` | Skin, cloth, domes: even detail matters more than angles | Figure: 2.0 degrees, sizes off by only 0.05 |
| `follow_active_quads(...)` | Belts, tracks, roads, straps built from quads: gives a straight strip | Needs one face that is already right. `uv_align("straighten")` is no substitute: it squashes an island to a line |
| `uv_rectify(region=, faces=)` | Sleeves, trouser legs, straps: a grid of quads cut open with `seam()` | One straight rectangle per piece, stretched into the region; no active quad needed |

Then, in this order:
1. `align_rotation("geometry", axis="z")` turns every island so that up on the model is up in the picture.
2. `average_island_scale()` gives every island the same detail.
3. `pack_islands(margin=0.01, rotate=false)` fits them into the square again. Always repack after step 1 or 2, or islands hang over the edge. `rotate=false` keeps them upright.
4. `uv_overlap()` must say `no overlapping UVs`.

Packing options that matter:
- `shape="aabb"` packs by rectangles. With dozens of islands it takes milliseconds where the default can take seconds (40 small islands: 5 s against 3 ms, with the same result). For a fixed gap use `margin=0.004, margin_method="fraction"`: 0.4 % of the picture, 4 px at 1024. Smaller gaps let colours bleed across seams when the model is seen from afar.
- UVs that lie outside the square are packed into the tile they happen to be in. Add `udim_source="custom_region", region=((0,0),(1,1))` to bring them home. Real UDIM tiles (several squares per material) are for film tools; games want one square. `name.uv-udim.png` exports one layout per tile.

### Recipes per shape

Each script runs as it is. To see the result, add `| mat("c", color_map="checker.png")` (section 7) and render.

**Pipe or can.** Hard edges plus one line at the back, outside and inside. Text comes out upright on the wall:
```marmor
can = pipe(0.5, 0.4, 1) | seam("sharp") | seam("dir:(0,0,1) and y>0.39 and x>-0.01 and x<0.01")
  | unwrap(method="conformal") | align_rotation("geometry", axis="z")
  | pack_islands(margin=0.01, rotate=false) | uv_overlap()
```
**Long bent limbs in a bake** (trees, tentacles, tails, roots): nothing to do. `bake()` and `game_ready()` lay a long bent piece straight before they pack, so its box is full. Still look at the baked picture once: if more than about a third is empty, the pieces are too few and too branched. Give the forks a field or a part of their own, or put thin repeated things (leaves, threads) on a `trim_sheet`, and only then think of a bigger texture.

**Where the empty space of a baked body goes.** Not into odd shapes, but into borders: every piece has a free border around it (1/256 of the picture, 8 pixels at 2048), and a round limb cut by angle falls into about eight narrow strips. On a plant with five legs and seven arms that was a third of the picture. `bake()` and `game_ready()` therefore join smooth neighbours that open flat without folds and hardly stretch, when a part has 48 pieces or more; sharp edges stay cuts. If still much is empty:
- A round limb opens as one long piece with one cut, and all pieces are tried in four quarter turns and several orders. Expect 50 to 60 % in use on a branched body (it was 43 % on our plant), more on compact ones.
- This needs a softly shaded part. `| smooth()` or `smooth(80)` on a grown body before the bake; with `smooth(30)` every facet of a coarse level counts as a sharp edge and stays a cut.
- `padding=4` at 2048 halves the borders. Good where all pieces have about the same colour (bark, rock, skin); keep the default where white lies beside black, or the far picture shows light seams.
- Count the pieces: hundreds of tiny ones mean a crumpled surface. Lower the relief in the shape and paint it as height instead.
- Look at the layout itself, not at the baked picture: the bake fills the gaps with colour, so they look used.

**Bent hose, cable, strap.** For a pattern that repeats, `uv_tile` is all a hose needs. `strap` is one straight strip inside the square, for painting:
```marmor
_bend = fillet_path([(0,0,0), (0,0,0.6), (0.4,0,1), (1.2,0,1)], 0.25)
hose = tube(_bend, r=0.08) | move(0, 0.5, 0) | uv_tile(size=0.5)
strap = tube(_bend, r=0.08)
  | uv_project("view", view="front", faces="nearest((0,-0.08,0.3))", orthographic=true)
  | follow_active_quads("nearest((0,-0.08,0.3))", mode="length_average", faces="tag:tube")
  | unwrap(method="conformal", faces="tag:cap_start or tag:cap_end") | average_island_scale()
  | pack_islands(margin=0.01, shape="aabb", rotate=false, udim_source="custom_region", region=((0,0),(1,1))) | uv_overlap()
```
**Dome or ball.** With the default UVs pictures shrink towards the poles. For even detail cut a dome at the rim and along one line up to the pole. A ball in two halves shows no seam from the front, but its sizes are off by 0.35 (rim against middle); add `seam("boundary(z<0)")` and `method="minimum_stretch"` for 0.05 with a seam round the equator:
```marmor
dome = sphere(0.5) | intersect(box(2, 2, 1, z0=0)) | seam("sharp") | seam("path((0,0.5,0), (0,0,0.5))")
  | unwrap(method="minimum_stretch", margin=0.01) | uv_overlap()
ball = sphere(0.5, at=(1.5,0,0)) | seam("boundary(y<0)") | unwrap(method="angle", margin=0.01)
  | align_rotation("geometry", axis="z") | pack_islands(margin=0.01, rotate=false) | uv_overlap()
```
**Tailored parts: sleeves, trouser legs, cuffs, straps, boot shafts.** Cut them like a tailor, then straighten every piece into a rectangle. Threads, stitches and folds then run straight, rectangles leave no waste between them, and the cloth gets the pixels that curved islands lose. On a space suit the automatic unwrap made 73 pieces on 35 % of the picture, with patches visible on the thighs; a proper unwrap 14 pieces on 55 %; five rectangles 93 %, with 14 pixels per centimetre instead of 8.6 at the same texture size.

- **One seam for each tube, where nobody looks:** inner leg, underside of the sleeve, middle of the back. One ring where a limb meets the trunk, under a strap or a shoulder piece.
- **Hidden faces** (turned-in hems, closed ends) go into a small corner or into the hole an armhole leaves.
- Rows and columns keep their mean real length, so a tapered leg is stretched by a tenth here and there. That does not show on cloth; keep it off parts with lettering.

```marmor
units("cm")
n = 16
_r = [9, 8.6, 7.4, 7, 7.6, 6.8, 6, 5.6]
_pts = [(r*cos(2*pi*i/n) + 0.12*k*k, r*sin(2*pi*i/n), 6*k) for k, r in enumerate(_r) for i in range(n)]
m = len(_r)
sleeve = polyhedron(_pts, [[k*n + i, k*n + (i+1) % n, (k+1)*n + (i+1) % n, (k+1)*n + i] for k in range(m-1) for i in range(n)] + [[n-1-i for i in range(n)], [(m-1)*n + i for i in range(n)]], tags=[("cloth", [i for i in range((m-1)*n)])])
  | subsurf(1) | seam("boundary(tag:cloth)") | seam("path((9,0,0),(11.48,0,42))") | unwrap(method="minimum_stretch")
  | uv_reset(faces="nearest((-7,0,20))") | follow_active_quads("nearest((-7,0,20))", mode="length_average", faces="tag:cloth")
  | uv_transform(scale=(1, 0.48), pivot="bounds", faces="tag:cloth") | uv_transform(scale=(0.02, 0.02), pivot="islands", faces="not tag:cloth")
  | pack_islands(margin=0.004, margin_method="fraction", rotate=false, udim_source="custom_region", region=((0,0),(1,1))) | uv_overlap() | smooth()
```

- `uv_reset` first makes the one starting quad an exact square. `follow_active_quads` copies the angles of its start: from a quad that leans a little, the whole sheet becomes a fan.
- `scale=(1, 0.48)` gives the quads their real proportions: here one is 1.4 cm wide and 3 cm long. Swap the two numbers if the checker shows tall boxes.
- `custom_region` brings the sheet back into the first square. Without it the pack stays in the tile where the sheet's middle lies, and the texture looks empty.
- **A whole garment from a script** (Python): lay every face flat at its (column, row) place in a second `polyhedron` with the faces in the same order, `uv_project("view", view="top", orthographic=true)`, then `cage | data_transfer(flat, data=["uvs"], loop_mapping="topology")` before `subsurf`. You decide the place and size of every rectangle, and nothing needs packing.

**Character or other organic form.** Cut it like a soft toy: front and back halves, then head, arms and legs off. This has no flipped faces and stands upright. Opening each limb with a single line looks tidier but is easy to get wrong: in our tests such islands folded over themselves (`flipped=3`). Cut limbs where they are a clean tube; a leg cut above the crotch joins both legs into one island.
```marmor
_joints = [(0,0,0), (0,0,0.45), (0,0,0.65), (0,0,0.85), (0,0,1.1), (0.35,0,0.5), (0.75,0,0.45), (-0.35,0,0.5), (-0.75,0,0.45), (0.14,0,-0.25), (0.16,0,-0.75), (-0.14,0,-0.25), (-0.16,0,-0.75)]
figure = skin(_joints, edges=[(0,1),(1,2),(2,3),(3,4),(1,5),(5,6),(1,7),(7,8),(0,9),(9,10),(0,11),(11,12)], radius=[0.17,0.2,0.09,0.16,0.12,0.08,0.06,0.08,0.06,0.1,0.07,0.1,0.07])
  | subsurf(2) | seam("boundary(y<0)")
  | seam("boundary(z>0.68)") | seam("boundary(x>0.25)") | seam("boundary(x<-0.25)") | seam("boundary(z<-0.32)")
  | unwrap(method="minimum_stretch", margin=0.01) | align_rotation("geometry", axis="z")
  | pack_islands(margin=0.01, rotate=false) | uv_overlap()
```
**Many bolts.** Unwrap one, then copy it. The copies share the same spot in the picture, which is right for a tiling or shared texture and saves space. For a bake or hand painting every copy needs its own spot, so repack:
```marmor
_bolt = cyl(0.05, 0.04, segs=6, z0=0) | bevel(top_rim, 0.006, 1) | smart_project(margin=0.02)
shared = _bolt | array(8, (0.15, 0, 0))
own = _bolt | array(8, (0.15, 0, 0)) | move(0, 0.5, 0) | pack_islands(margin=0.01, shape="aabb") | uv_overlap()
```

## 4. A tiling picture at its real size

You need one fact from the user: **how many metres wide is what the picture shows?** If they don't know, count: a brick course is about 7.5 cm, a floorboard 10 to 20 cm wide. That number is `size=`, in model units.

`uv_tile(size=1)` maps any part at that size: upright and unmirrored on all sides, bevels and openings included. The pattern has a fixed place in the world, so walls that touch continue one another. Round bodies are unrolled with the seam at the back and a whole number of repeats:
```marmor
wall_a = box(3, 0.3, 2.4, z0=0) | cut(box(0.9, 1, 2, z0=0)) | uv_tile(size=1)
wall_b = box(2, 0.3, 2.4, at=(2.5, 0, 0), z0=0) | uv_tile(size=1)
tower = cyl(0.8, 2.4, segs=48, z0=0, at=(4.6, 0, 0)) | uv_tile(size=1, faces="side")
```
Now the picture itself. Two ways to put it on look the same until you bake:
- **One simple part:** `mat("brick", color_map="brick.png") | uv_tile(size=1)`. `bake()` and `game_ready()` copy the picture into the model's own texture: with a 512 px texture our 4 m wall fell from 1024 to 109 px per m.
- **Several parts, large parts, or a game:** a `tile_sheet`. All parts share one picture, it survives `bake()` and `game_ready()` at full sharpness on every level of detail, and `tint=` gives another shade of the same picture. (`mat(..., shared=true)` asks the same for an ordinary image material.)
```text
tile_sheet("brick", color_map="brick.png", normal_map="brick_n.png", orm_map="brick_orm.png", size=1)
wall_a = wall_a | uv_tile("brick")      # wall_b: uv_tile("brick", tint="#ccbbaa"), tower: uv_tile("brick", faces="side")
game_ready(name="ruin")                 # the log says: shared sheets kept: brick, brick_ccbbaa
```
- `turn=90` turns wood grain, `offset=(0.25, 0)` slides the pattern by a quarter picture, `scale=0.5` shows it at half size.
- **Paint or a decal on a part that wears a sheet sends that whole part back into the bake**, and the sharpness is gone (1024 to 150 px per m with a 512 px texture). Put the sign or the dirt on a thin part of its own.
- Cones, tapered cups and bent hoses are unrolled too: rows stay level round a cone, and along a hose the pattern follows the bends.
- **Not for** a ball or dome: it breaks into turned patches. Section 3 has the recipe. A round body with fewer than 8 segments counts as flat facets.
- Strips of trim, sheets made from your own parts, whole buildings: skill `marmor-environments`.

### Which file goes where

| File the user has | Argument | Kind |
|---|---|---|
| albedo, base colour, diffuse; emission | `color_map=` (its alpha is opacity); `emissive_map=` | colour |
| normal | `normal_map=` | data |
| roughness, metallic, AO, opacity as separate files | `roughness_map=`, `metallic_map=`, `ao_map=`, `opacity_map=` (red channel) | data |
| one ORM or ARM file (R = AO, G = roughness, B = metallic) | `orm_map=`, replaces those three | data |

- Marmor treats colour files as sRGB and data files as plain numbers by argument, so a file in the wrong argument looks wrong. **Glossiness** is the opposite of roughness: invert it first. A Unity mask map has another channel order, so split it.
- **DirectX or OpenGL normal map?** File names often say `_dx` or `_gl`. In the picture, a bump whose **upper** edge is light green is OpenGL. The wrong choice turns bumps into dents. For DirectX (Unreal, many game textures) add `normal_format="directx"`.
- **Limits:** PNG or baseline JPEG, up to 8192 px a side and 64 MB a file. Progressive JPEGs must be saved again. Any proportions work; for games use powers of two.

### Detail maps: near looks at very large models

A tree 50 m high with three 2048 textures has about 60 pixels per metre. From far that is enough, from near it is a blur. Games keep the baked textures for the large forms and lay a small picture over them that repeats every metre or two, only near the camera.

```
LIMBS = [...]                       # the rows the limbs were built from, with radii
tree = load("tree_baked.glb", parts=["wood"])
  | uv_along(LIMBS, size=2, map="detail")
  | detail_layer(color="bark_color.png", normal="bark_normal.png", surface="bark_surface.png", over="not_green")
  | detail_layer(color="moss_color.png", normal="moss_normal.png", surface="moss_surface.png", over="green")
```

- **Moss, snow and sand lie on top, they do not blend.** A soft green haze on bark looks sprayed on. Lay the bark everywhere (`over="all"`) and then the moss as a patch: `detail_layer(color=, normal=, surface=, over="green", patch="#4F9484", ragged=0.22, lift=0.012)`. It replaces what is under it, its edge is sharp, the rim is raised, and a thin shadow lies beside it. The blue channel of its surface picture is the shape of the edge: large lobes (4 a metre), small ones (15 a metre), then the shoots. The baked green below only says where moss grows; its own soft border is hidden under the patch.
- For this the baked moss must be clearly greener than red (0.1 or more in the stored colour). Olive moss does not pass; shift it a little to green.
- The colour picture is a factor: 0.5 changes nothing. Keep its mean at 0.5, or the whole tree gets darker.
- The pictures need no large spots. What catches the eye repeats visibly every two metres; spots belong into the baked textures.
- The layer shows in `--mode photo` only. Hand the pictures, the size of a repeat and the rule for moss over to whoever writes the shader.
- Lay it on the levels of detail seen from near, not on the far ones.

## 5. Put faces on exact spots of an image

Atlas, label sheet, sign, screen, picture frame: `uv_fit(faces, px=(x, y, w, h))` lays each selected surface, upright, onto that rectangle. Pixels count from the image's **top left**, as every paint program shows them; the other faces stay as they are.
```marmor
crate = box(1.3, 0.8, 1) | uv_fit("front", px=(4, 4, 332, 248), image=(1024, 512)) | uv_fit("back", px=(344, 4, 332, 248), image=(1024, 512))
  | uv_fit("left or right", px=(684, 4, 332, 248), image=(1024, 512), fit="cover") | uv_fit("top", px=(344, 260, 332, 248), image=(1024, 512))
sign = extrude2d([(-1,0), (1,0), (1,0.8), (0,1.1), (-1,0.8)], 0, 0.06) | rot(90, 0, 0) | move(2.2, 0, -0.5)
  | mat("print", color=(0.9, 0.9, 0.85), faces="front or back") | uv_fit("front or back", image=(1024, 512), fit="cover")
  | mat("rim", color=(0.3, 0.3, 0.32), faces="not (front or back)")
```
The gable sign shows that both flat faces of an extrusion read normally; its rim gets a plain material. With the real file, put the material first and leave `image=` out, because the size comes from the picture: `mat("crate", color_map="atlas.png", shared=true) | uv_fit("front", px=(4, 4, 332, 248))`. `shared=true` keeps the user's file as it is through `bake()` and `game_ready()`, at the price of one more material; without it the picture is copied into the model's own texture and small print blurs.

| Option | What it does |
|---|---|
| nothing, or `region=((u0,v0),(u1,v1))` | The whole picture, or a rectangle in UV units (from the bottom left) |
| `fit="stretch"` (default) | Fills the face exactly. When the proportions differ the log says `the picture is pulled out of proportion 1.3 times`: 332 x 248 px suits a 1.3 x 1 m face |
| `fit="cover"` | Keeps proportions, fills the face, crops the overhang. Right for photos |
| `fit="contain"` | Keeps proportions, shows everything, and also what lies **around** the rectangle: neighbours in an atlas, or a repeat of the picture. Needs an empty margin |
| `turn=90`, `flip=true` | Turns the picture a quarter to the left; mirrors it |
| `group="all"` | Surfaces that look the same way share one picture, such as a mural over planks. Without it each plank gets its own |
| `wrap="round"` | Bends the picture round a curved selection. `"flat"` puts it on every facet |

- On a bevelled box `"front"` is only the flat part. The bevel keeps its old UVs: give it a plain material, or select it too.
- Any other face: `uv_fit("tag:panel")`. A gable or an L gets the rectangle around its outline, so the picture loses its corners but is never bent.

**Bottle with a label.** The label ends where the mesh has an edge, so give the profile a ring at its top and bottom. A 2:1 label must be half as high as it is wide along the curve: a quarter circle at r = 0.4 is 0.63 m wide, so 0.31 m high; all the way round is 2.51 m, so 1.26 m high:
```marmor
bottle = revolve([(0,0), (0.4,0), (0.4,0.5), (0.4,0.814), (0.4,1.4), (0.15,1.8), (0.15,2.1), (0,2.1)], segs=48)
  | tag("z>0.51 and z<0.81 and y<-0.282", "label") | mat("glass", color=(0.2, 0.35, 0.15), roughness=0.1)
  | mat("paper", color=(0.95, 0.93, 0.85), faces="tag:label") | uv_fit("tag:label", wrap="round")
```
**All the way round**, also on a tapered cup: `uv_fit("side")`. The middle of the picture is at the front, the seam at the back.

## 6. Painted textures, loaded models, lightmaps

**Hand painting outside Marmor.** Unwrap, export `model.uv-2048.png` (or `.uv.svg`) next to the `.glb`, and let the user paint on a layer under those lines. The file has the same orientation as the texture: apply it with `color_map="painted.png"`, nothing to flip. Any change to the shape or seams afterwards moves the islands, so freeze the model first.

**Keep the UVs of a loaded model.** `load("chair.glb") | mat("wood", color_map="chair.png")` puts the user's picture where they painted it. UVs come in from `.glb` (first UV set, with or without images inside) and from `.obj`. Do not unwrap again, or the picture no longer fits.
- An `.obj` from Blender lies on its back, because the format has Y up: `load("chair.obj") | rot(90, 0, 0)`. A `.glb` stands up by itself.
- **Hard dark triangles on a soft, baked model?** A loaded part is shaded with the 30 degree default. Add `| smooth()` after `load(...)`, as its normal map expects.
- Models with open edges fail the watertight check. Use `--no-strict` (MCP: `strict=false`): the files are written although the log says `WT=BAD`. `textured faces have no UVs` means the file has none: ask for an export with UVs, or unwrap and repaint.

**Paint on top of a picture.** `edge_wear`, `dirt` and decals go over an image material at `bake()`. Own UVs without overlaps are kept (`own UVs kept`); tiled UVs overlap, so the bake makes new ones and copies the picture over, less sharp. `bake(uv="keep")` refuses overlaps.

**Lightmap.** The first map tiles the picture, the second has a private spot for every face:
```marmor
room = box(3, 2, 1.2, z0=0) | uv_tile(size=1)
  | uv_map("lightmap") | unwrap(margin=0.02) | uv_overlap() | uv_map("UVMap")
```
The `.glb` then has `TEXCOORD_0` for the material and `TEXCOORD_1` for light (Unity's UV2, Unreal's channel 1). `uv_map("UVMap")` at the end makes the first map active again. `lightmap_pack(margin=0.1)` in place of `unwrap` gives every face its own box.

`game_ready` drops maps you made. When parts wear a `tile_sheet` or `trim_sheet` it makes a second set of its own, without overlaps, puts the ambient occlusion of the whole model on it, and an engine can bake light on the same set (`marmor-environments`, section 8).

## 7. Check it

**1. A numbered checker.** Letters show at once what a plain checker hides: mirrored, turned, stretched. Save this as `checker.marmor`:
```text
def row(p, l, y) = p | text_decal(l + "1 " + l + "2 " + l + "3 " + l + "4", face="top", size=0.0848, position=(0, y), color="#111111", font="plain")
checker = plane(1, at=(0.125, 0.125, 0)) | mat("checker", color="#F2D9B0", roughness=1)
  | paint("#7FB2E5", pattern="checker", scale=0.5)
  | row("A", 0.375) | row("B", 0.125) | row("C", -0.125) | row("D", -0.375)
bake(resolution=512)
# then in the shell; the picture is checker/separate.textures/atlas_BaseColor.png:
#   marmor eval --scene --out checker/separate.textures checker.marmor
```
Row A is the top of the picture, column 1 its left. Put it on the model with `color_map=`, render `front`, `back`, `left`, `right`, `top` and `iso`, and look: letters readable, squares square, about the same size everywhere, no jump on the front.

**2. The layout.** `--out part.uv.png` (or `.uv.svg`) draws the islands; darker areas are overlaps. The strongest test is to use that file as the picture: `mat("test", color_map="part.uv.png")`. If the lines run exactly along the model's edges, a painted texture will fit.

**3. The numbers** in the log:

| Number | Good | Otherwise |
|---|---|---|
| `flipped=` / `inv=` | 0 | Parts of the picture are mirrored or folded over. Add a seam. |
| `angle_err=` | under 3 degrees | Letters lean. Shorten islands or add seams. |
| `area_err=` | under 0.25 | Detail is uneven: some areas look blurry. Use `minimum_stretch`. |
| `util=` | 50 to 75 % | The rest of the picture is wasted. Pack again, or split long islands. |
| `uv_overlap` | none for a bake, painting, lightmap | Fine only for shared and tiling pictures. |
| `is a closed band: add a seam along its side` | absent | A tube without a cut: it gets squashed into a ring. |

**4. The sharpness.** Texel density is the number of picture pixels per metre of surface. On a 1080-line screen with a 60 degree view a texture is sharp from `935 / density` metres away: 512 px per m from 1.8 m, 256 from 3.7 m. Common studio values, not measured by us: first-person game 512 to 1024 px per m, third-person 256 to 512, background 128 or less.
```marmor
wall = box(3, 0.3, 2.4, z0=0) | uv_tile(size=4)
post = box(0.3, 0.3, 2.4, z0=0, at=(2, 0, 0)) | smart_project() | texel_density(512)
texel_density()
```
`texel_density()` reports the scene and names the lowest parts, `texel_density(post)` one part. A part without an image counts as 2048 px. For a tiling picture the density is its width in pixels divided by `size`. `| texel_density(512)` rescales the islands, each about its own middle: they may leave the square and no longer continue the neighbour's pattern, so never use it on an atlas, a painted texture or after `uv_tile`. There, take a larger picture.
- `--view iso+density` (`+density=512` sets the target): green as wanted, orange half, red a quarter or less, blue double, violet four times. Squares should be square and equally big.
- `--view iso+wire` or `iso+tris`: the textured model with its edges or triangles on top. Does the picture end at an edge?
- What a player sees: `marmor render --scene --eye 0,-3,1.6 --look 0,0,1.2 --fov 60 --size 1920x1080 --mode blur --out blur.png wall.marmor`. Green is sharp; orange shows one texel on 2 x 2, red on 4 x 4 screen pixels. Use the real screen size: a smaller picture looks sharper than the game will.

## 8. Common mistakes

| You see | Cause | Fix |
|---|---|---|
| Text backwards on the back or left | `uv_project("cube")`, or `mirror` after mapping | `uv_tile` or `uv_fit`, map last |
| One flat colour, or streaks, on some faces | Those faces have no UV area | `uv_tile`, or `uv_fit` on those faces |
| Bricks different in size from wall to wall | `uv_project` used, or mapped before scaling | `uv_tile` after scaling |
| Pattern or label slants on a tilted part | The part has no straight long edges to follow | Map, then `rot`; or `up=` |
| Sharp in the preview, blurry after `game_ready` | The picture was copied into the model's own texture | `tile_sheet` or `shared=true`, no paint on that part |
| Texture fits no longer after an edit | A cut or bevel changed the islands | UVs last; keep the seams in the script |
